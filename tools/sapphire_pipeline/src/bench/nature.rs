//! The benchmark's nature zone (M6 W1): a generated landscape of terrain, water, trees and grass, with a dusk
//! day, a weather plan that rains, a probe grid and reflection probes, which cooks as a zone the sandbox opens.
//! The unit every world-look, foliage, water, weather and environment package is priced and judged on, as the
//! district is for the city (m6-plan, W1).
//!
//! `bench/nature/` holds:
//!
//! | File | What |
//! |---|---|
//! | `nature.ron` | [`BenchNature`]: the hills, the named areas, the trees, the walks, the look, the probes and each preset's scale |
//! | `nature_day.ron` | The zone's day (M6 W20): the look-dev town's sunrise, morning, midday, afternoon and golden hour brought to open land, Y9's morning, and the district's dusk and night keys word for word |
//! | `nature.weather.ron` | The weather states its plan and the units' arms name: the shipped presets |
//! | `day.weather_plan.ron`, `day_sandstorm.weather_plan.ron` | Exit test 15's day (M6 Y9) and its sandstorm arm: plans the sandbox lays over the zone's own (`--weather-plan`), walked by the `day` rail; never cooked |
//! | `day.weather.ron` | Their states: `nature.weather.ron` with every change a fifth as long, for 600× |
//! | `surfaces/<name>.ptex.ron` | The grounds' procedural texture specs ([`crate::procedural`]) |
//!
//! # The layout
//!
//! The zone is `sapphire_synthetic_zone::nature`'s extent, 2,048 m east to west and 1,280 m north to south, in
//! cells of 64 m (+X east, +Z south). Its simulation half is that module's, written here as its code builds it:
//! the water (a lake, a river running into it and a frozen pond), the clearing's fight of six, its colliders.
//! Everything else is presentation, but for the terrain's heights, which the simulation stands on too:
//!
//! - **Terrain** (M6 W13a, `ground/nature.terrain.ron`): a tile a cell at 1 m (`ground/nature.<x>.<z>.tile`),
//!   its heights the simulation's land (`sapphire_synthetic_zone::nature::land`: rolling hills of value noise on
//!   integer hashes, shaped by each named area, cut under every water body and flat at 0 over the clearing,
//!   which the colliders stand for), its control map each sample's ground as a layer of
//!   `ground/nature.terrainlayers.ron` blended across the areas' edges (W13b), the grounds' colour and normal
//!   maps, its tint a broad macro tint (W13b), and its look `ground/nature.ground.material.ron` (W13b: the
//!   family's defaults, rock over the steep slopes). The ground's look (M6 W21): the table's layers in an order of
//!   their own (`LAYER_ORDER`: meadow, sand, rock, snow, then the forest floor, which Mobile-Low's four layers
//!   draw as the meadow, so the pond's snow stays snow there); the rock a natural pattern (faceted faces, strata,
//!   long cracks: [`crate::procedural`]'s `Rock`) repeating every 12 m, the other grounds every 4 m; the macro
//!   tint ±13 to ±15% in value about each ground's middle, in patches of 48, 12 and 5 m, lighter and warmer on the
//!   land's crowns and darker and cooler in its hollows (its curvature from `land`'s heights), ±3% on sand and
//!   never darker on snow, blended across the areas' edges as the layers are; the slope rule a wide ramp, 28 to
//!   48 degrees, read by the renderer from the ground's broad slope; and the zone's grounds' desaturation
//!   (W20's). The zone names it, so it collides, navigates and draws as W12 and W13 have it, and the water's
//!   beds read it. Its one hole (W13c, `land::PIT`) is a cut at the cave mound's west foot into a pit the
//!   simulation's colliders floor and wall, lined with rock blocks (`prefabs/pit.assembly.ron`) merged into its
//!   cell.
//! - **Kinds of ground** (`surfaces`, W13c): the footsteps' kinds a layer of the terrain and the clearing's
//!   ground, presentation alone. Snow's and sand's take a boot's print that falling snow or blown sand fills back
//!   in, grass's and stone's none, so a walk leaves a trail on the frozen pond's snow and the coast's sand alone
//!   (V7's footprints).
//! - **Cell meshes** of the same land (`terrain/tile_<x>_<z>.glb`, an instance each, `tile_quads` a side): what
//!   the probe grid bakes against, and the ground the terrain's drawing is measured against. Each draws the
//!   ground of the area its middle stands in.
//! - **The named areas** (`areas`): the forest block (1 km², its plants a foliage document's since G2b), the
//!   coast, the cave, the valley and the frozen pond, each ground shaped as its row asks; the forest keeps a stone
//!   marker at its middle, which G10's vines hang on (the others went with M6 W22). The valley's bowl steps down in
//!   terraces to a floor in swells (W22, `land`'s shaping), its ground the meadow's with rock on its steps by the
//!   slope rule (W21's), and holds mist (`fog_volumes`, M6 V2): ten fog volumes, more than any tier draws, so a
//!   frame's nearest choose. The cave's mound holds the cave (M6 V3, `prefabs/cave.assembly.ron` in place of its marker): a
//!   tunnel from the mound's west into a roofed chamber, rock boxes of the generator's own, with no collider, so
//!   the simulation stands on the mound's terrain alone. A dark fog volume fills it and two flickering torches light it
//!   (`fog_volumes`' `cave_dark` and `lights`).
//! - **Trees** (`trees`): the trees part's species at their ages (`bench/trees/`, by ID), instances on a jittered
//!   grid sparse over the meadow, clear of water, the clearing and the walks.
//! - **The forest and the meadow's grass** (M6 G2b, M6 G11, [`forest`], `forest.foliage.ron`): the forest block's
//!   trees in groves, G6b's cover and grass, and the open meadow's grass and flowers, as a foliage document the zone
//!   names: the scatter cook places its rules' plants in the block's cells, and the grass grows about the camera
//!   (W15a) where the terrain's cover says, `meadow_cover`'s over the meadow: 60 to 90% with bare patches, none on a
//!   walk, by the water or on the clearing.
//! - **The land's shape** (M6 W22, `land`'s shaping): a rim of hills along the zone's edge, a cliff across the river
//!   at its fall with the pool at its foot, the valley's terraces and two rocky points running from the coast into
//!   the sea, each nothing on the land's paths (`land::PATHS`, every walk one of them) or over the probes' ground.
//! - **Rocks** (M6 W22, `sapphire_synthetic_zone::nature::ROCKS`): the cover's stones in the river (H3b's rapids'
//!   rock among them, where its block stood) and its outcrops (`bench/cover/species/outcrop.cover.ron`, 4 to 20 m)
//!   either side of the falls' lip, on the valley's terraces, on the coast's points and alone as landmarks, each an
//!   instance of the cover part's model scaled to its width; those by the water and the falls collide. The far
//!   outcrops, every one no body meets, are far dressing (M6 W22b, `Instance::far`), which Mobile-Low leaves out, so
//!   it draws fewer rocks. Nothing grows in a rock (M6 W22b): the meadow's trees keep a crown's reach off each, the
//!   forest's rules keep off the one in the block by a clearing each, and the terrain's cover grows no grass in one.
//! - **Scale cues** (M6 W22b, `cues`): two ruins of the town's builtins in stone beside the valley walk and the
//!   trail, and three fence runs beside the nature walk and on the coast's dunes, clear of every walk and lamp; and
//!   a worn path of packed earth along the treads of the walks that keep a corridor, a terrain layer the control map
//!   overlays there over the meadow and the forest floor.
//! - **The far ring** (M6 W22, [`ring`], `ring/`): two ranges past the edge, forested ridges from its foot and pale
//!   massifs at 2 to 3 km, and three islands in the open sea to the east, in sectors placed in the backdrop over a
//!   palette of their own, each with a coarser level the phones draw.
//! - **Floaters** (M6 H5, [`floaters`]): lily pads, crates and a small boat on the lake, two tethered crates on the
//!   river and a line of buoys along the coast's sea, each its own mesh, riding the water's waves.
//! - **The look:** `nature_day.ron` and a weather plan over `nature.weather.ron` (clear by day, rain from 19:00),
//!   wind and fog; no sky of its own, by decision (M6 W20): the sandbox draws the look-dev town's (its cumulus lit
//!   by the key light) in every zone, so a copy named here changed no pixel and packed the town's maps a second
//!   time (17.8 MB on disk). A game host draws the stage's `content::SKY` here until the zone names a sky, which a
//!   sky named across packs, not copied, would close; a
//!   probe grid over the walks' ground ([`NatureGrid`]); reflection probes over the water, the
//!   clearing and the meadow, each body's named as the body is, which its surface reflects. Fog volumes
//!   (`fog_volumes`) and lights (`lights`) are the zone's own, each standing its `position.y` over the terrain at
//!   its `x, z`. The walk's lamps (M6 V10) hang a warm light each, in a small glowing head (M6 V10b) from the arm
//!   of an iron post on a footing (M6 V10c, `prefabs/walk_lamp*.assembly.ron`).
//! - **Ambient life** (M6 V9, [`AMBIENCES`]): three atmosphere volumes at no strength, which tint nothing and
//!   carry an ambience each: pollen by day over the meadow the walk crosses, the lake's fireflies by night, over
//!   it and its shores, and dust in the cave's area, about its cave (M6 V3). No ambience of the zone's
//!   own: the shipped pollen would play in the `terrain-nature-*` goldens at 10:00, whose eye stands by the
//!   clearing, out of every volume's reach; CI's backends hold those goldens too.
//! - **Walks** (`walks`): rails a zone walk follows (`--zone-walk <name>`), each point at the terrain's height:
//!   `walk` along the river and the lake to the clearing, `forest` into the forest block, `overlook` standing
//!   over it, `overlook_turn` turning in place there, west to east, in 4 s at 0.7854 m/s (M6 W25), `edge`
//!   along its east edge where the meadow meets its floor (W13b), `shore_edge` along the coast's west edge where
//!   the meadow meets the sand (W21), `coast` along the shore,
//!   `coast_dive` down the beach, `lake_shore` on the lake's west shore facing its floaters (M6 H5), `valley` down into
//!   the valley's mist and out across its floor (M6 V2), `cave` up the mound and through the tunnel into the cave's
//!   chamber (M6 V3), `pit` along the cave mound's foot to the cut (W13c), `trail` out across the frozen pond's snow
//!   and back beside its way out, then on round the pond (V7's footprints), `day` (exit test 15's, M6 Y9) and `all`,
//!   the every-feature walk through the forest, the pond, the cave, the valley and the coast to under the sea (M6
//!   W1b).
//!
//! # Presets
//!
//! A preset changes only the grounds' texture size and how dense the trees and the forest's cover stand ([`NatureScale`]):
//! the layout, terrain, water, walks and the simulation half are every preset's, so one replay plays on any. The
//! phones' tree is the desktop's.
//!
//! # Determinism
//!
//! Integer hashes, the four operations, `floor` and `sqrt` only: no transcendental is reached, and every turn
//! is a whole multiple of 15 degrees.

use std::collections::BTreeMap;
use std::fs;
use std::num::NonZeroU32;
use std::path::Path;

use bevy_reflect::TypePath;
use sapphire_assets::AssetId;
use sapphire_assets::material::{
    DistanceStylization, EnvironmentMaterial, MaterialDocument, Terminator, TerrainMaterial, TerrainSlope,
};
use sapphire_math::det;
use sapphire_reflect::Versioned;
use sapphire_synthetic_zone::nature as simulation;
use sapphire_synthetic_zone::nature::land::{self, distance, seed, segment, unit};
use sapphire_zone::atmosphere::AtmosphereVolume;
use sapphire_zone::document::{Instance, Light, LightShape, Placement, Spline, ZoneDocument};
use sapphire_zone::grid::Grid;
use sapphire_zone::terrain::tile::TILE_SUFFIX;
use sapphire_zone::terrain::{
    Control, LAYERS_SUFFIX, MAX_LOW_COLOR, MOBILE_LOW_LAYERS, SPACING, TERRAIN_SUFFIX, TerrainDocument,
    TerrainLayer, TerrainLayersDocument, TerrainTileEntry,
};
use sapphire_zone::water::WaterBody;
use sapphire_zone::weather::ZoneWeatherPlan;
use sapphire_zone::{EffectPlacement, Hours, LightBeam};
use sapphire_zone::{ReflectionProbe, ZoneFog, ZoneFogVolume, ZoneShape, ZoneSurfaces, ZoneWind};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{BenchError, Preset, Presets, Source, asset_id, document_bytes, read_document};
use crate::ambience::AmbienceSettings;
use crate::colliders::ColliderSettings;
use crate::cook::Cook;
use crate::foliage::FoliageDocumentSettings;
use crate::gltf_writer::{Geometry, GltfWriter};
use crate::material::MaterialSettings;
use crate::meta::{ImportSettings, MeshSettings};
use crate::optimize::{LodLevel, LodSettings};
use crate::probes::{
    BakeBounds, BakeMesh, BakeTimeline, PerCook, ProbeGridDocument, ProbeGridSettings, ShOrder,
};
use crate::procedural::{self, ProceduralSettings, ProceduralTexture, SurfaceMap};
use crate::samples::noise;
use crate::texture::{ColorSettings, MaxSize, TextureClass, TextureSettings};
use crate::tree;
use crate::zone::ZoneSettings;
use cues::{CUE_TREE_CLEAR, cue_sources, scale_cues};

/// This part's folder, under `bench/` and in the output.
pub const PART: &str = "nature";
/// The zone's source, in the part's output: `--zone nature` opens it.
pub const ZONE: &str = "nature.zone.ron";
/// The clearing's fight, in the part's output.
pub const ENCOUNTER: &str = "clearing.encounter.ron";
/// The day the zone names, in the part's output.
pub const DAY: &str = "nature_day.ron";
/// The weather states the zone's plan names, in the part's output.
pub const WEATHER: &str = "nature.weather.ron";
/// The zone's colliders, in the part's output: what the clearing's fight stands on.
pub const COLLIDERS: &str = "nature.colliders.ron";
/// The zone's ambient probe grid, in the part's output.
pub const PROBES: &str = "nature.probes.ron";
/// The rail the nature walk follows (`--zone-walk walk`), along the river and the lake into the clearing.
pub const WALK: &str = "walk";
/// The cell meshes' one slot.
pub const GROUND_SLOT: &str = "ground";
/// Where the terrain's document, layer table and tiles are, in the part's output.
pub const TERRAIN_DIR: &str = "ground";
/// How far one repeat of a terrain layer's textures reaches, in metres: the cell meshes' UVs repeat every 4 m.
const TERRAIN_TILING: f32 = 4.0;
/// The ground the terrain's slope rule lays over steep ground (M6 W13b).
const SLOPE_GROUND: &str = "rock";
/// How far one repeat of the rock's textures reaches on the terrain, in metres (M6 W21): its faces are 2 to 6 m,
/// so it repeats far wider than the other grounds' 4 m.
const ROCK_TILING: f32 = 12.0;
/// The slope rule's ramp, in degrees from level (M6 W21): wide, so rock comes in over a hillside's steepening
/// rather than at a line, its noise breaking the line further where the tier draws it.
const SLOPE_START: f32 = 28.0;
const SLOPE_END: f32 = 48.0;
/// The terrain's layers in the table's order (M6 W21), each a ground's stem: Mobile-Low draws the first
/// [`MOBILE_LOW_LAYERS`] as they are and the rest as the zone's ground, so the meadow, sand, rock and snow keep
/// their looks there and the forest floor, under its trees, stands in as the meadow. A ground not named here
/// follows them, in the areas' order.
const LAYER_ORDER: [&str; 6] = ["meadow", "sand", "rock", "snow", "forest_floor", PATH_GROUND];
/// The worn path's ground (M6 W22b): packed earth the terrain lays along the treads of the walks that keep a
/// corridor, over the meadow and the forest floor ([`PATH_ON`]), as its control map's overlay ([`worn`]). Past
/// Mobile-Low's four layers, so it draws there as the meadow in its own colour.
const PATH_GROUND: &str = "path";
/// The grounds a path wears into: not sand, snow or rock, whose own grounds a walk's tread already reads on.
const PATH_ON: [&str; 2] = ["meadow", "forest_floor"];
/// Half the width of a walk's tread its path wears whole, and how far from its rail the path has frayed to nothing,
/// in metres: a footpath a body and a half wide, inside the corridor the grass keeps clear.
const PATH_TREAD: [f32; 2] = [0.7, 1.7];

/// The shortest walk whose tread wears a path, in metres (M6 W22b): a shorter one is a standpoint a view is taken
/// from (`falls`, `vines`), not a way anyone walks, so it wears no patch of earth that leads nowhere.
const PATH_SHORTEST: f32 = 20.0;

/// The most trees a preset may stand: well under a zone's entries, so a typo can't make millions.
const MAX_SCATTERED: usize = 100_000;
/// How far apart a walk's points are laid, in metres, each at the terrain's height.
const WALK_STEP: f32 = 8.0;
/// How far from a water body's edge nothing stands, and no walk goes but beside ice (which nobody wades into: the
/// `pond` view stands a metre from the frozen pond), in metres.
const WATER_CLEAR: f32 = 4.0;
/// How far past a rock's footprint (half its width about its middle, [`from_rocks`]) nothing grows, in metres (M6
/// W22b): the cover and the grass a metre, and a tree its crown's reach, 0.34 of an old broadleaf's 13 m and a grove's
/// scale over it, so no crown stands in the stone.
const ROCK_CLEAR: f32 = 1.0;
const ROCK_CROWN: f32 = 5.0;
/// The lamps along the nature walk (M6 V10): one every this many metres of it, from its start.
const LAMP_SPACING: f32 = 40.0;
/// How far to the walk's left a lamp's light hangs, inside the corridor trees keep clear of, and how high over the
/// terrain, in metres.
const LAMP_SIDE: f32 = 2.0;
const LAMP_HEIGHT: f32 = 4.5;
/// How far a lamp's beam reaches, short of flat ground under it by half a metre, so its far cap doesn't lie on the
/// terrain (where the phones' main pass would draw it against the ground's depth).
const LAMP_BEAM: f32 = 4.0;
/// A walk lamp's light (M6 V10, retuned by M6 V10c): a deep amber, at about the district lanterns' brightness,
/// since a light here is as bright wherever it reaches (no inverse square). The meadow's turf is about twice as green
/// as red (linear 0.175, 0.361, 0.070), so the light's green must be well under half its red for what it adds to the
/// turf to read redder than green: at 0.38 it adds red about 1.3 times its green, amber; at 0.48 the two were equal,
/// a pale olive. V10's pale warm `[1.0, 0.72, 0.42]` × 8 stood the pool ten to twenty times over the dusk meadow's
/// light, so the tone curve flattened it into a yellow-green plateau whose visible rim was the cone's last few
/// degrees.
const LAMP_COLOR: [f32; 3] = [1.0, 0.38, 0.12];
const LAMP_INTENSITY: f32 = 2.0;
/// The lamp's reach, short enough that its smooth window falls across the pool too (to about a quarter of the
/// middle's light at the cone's edge on flat ground), and its spot's cone: soft from near the axis to the outer
/// angle, so the pool falls from its middle to nothing with no flat top and no rim. The outer angle is V10's, so the
/// beams keep their cones.
const LAMP_RANGE: f32 = 8.0;
const LAMP_INNER_DEGREES: f32 = 6.0;
const LAMP_OUTER_DEGREES: f32 = 40.0;
/// A beam's strength: what keeps the beams' light (colour × intensity × strength) at V10's luminance, whose light
/// was `[1.0, 0.72, 0.42]` × 8 at strength 1, so the beams are as bright and their order for the cap's slots as
/// it was.
const LAMP_BEAM_STRENGTH: f32 = luminance([8.0, 5.76, 3.36]) / (LAMP_INTENSITY * luminance(LAMP_COLOR));
/// A lamp's post (M6 V10c): this far beyond its light from the walk, under an arm that reaches back over the head,
/// so on flat ground its near face stands outside the spot's cone of V10's inner 26° (`tan 26° × 4.5`, about 2.2 m)
/// and the light and its beam leave it mostly dark; and its iron's thickness, in metres.
const LAMP_POST_OUT: f32 = 2.3;
const LAMP_POST_WIDTH: f32 = 0.14;
/// How far from every walk's rail a lamp's post stands, in metres, so no walking body meets it and it needs no
/// collider: a body's radius and a margin.
const LAMP_WALK_CLEAR: f32 = 1.5;
/// How far along the walk a lamp may slide from its place every [`LAMP_SPACING`] to a clear spot (M6 V10c), and how
/// near the lamp before it on its side it may come, in metres: far enough for the walk's last lamp, whose place is
/// on the clearing where the walk ends, to come back to where the walk enters it.
const LAMP_SLIDE: f32 = 1.5 * LAMP_SPACING;
const LAMP_GAP: f32 = 15.0;
/// A lamp's glowing head (M6 V10b): a cube this many metres a side about its light. Glare's star (M6 V15) needs a
/// light about 10 to 40 output pixels across at 640 × 360, and one much smaller throws none whatever its brightness
/// (its surround's blur takes it): this is about 13 px from 16 m, the lamp ahead as the walk nears it, and 7 px from
/// 30 m, the next one on.
const LAMP_HEAD: f32 = 0.6;
/// The head's emission, linear, before time of day's emission key: the lamp's own colour ([`LAMP_COLOR`], M6 V10c) at
/// the luminance of V10b's `[3.0, 2.16, 1.26]`, so the head, its beam and its pool read as one amber, and bloom and
/// glare see the head as bright as before. At night (key 1, exposure +0.8) it reads about 5 exposed, well past bloom's
/// threshold and glare's; at 13:00 (key 0.08) 0.24, and at 10:00, which blends from the night (key about 0.28,
/// exposure about 0), 0.83, both under bloom's threshold there, so it throws no glare by day (by luminance).
const LAMP_HEAD_EMISSION: [f32; 3] = scaled(LAMP_COLOR, luminance([3.0, 2.16, 1.26]) / luminance(LAMP_COLOR));
/// The head's housing, linear base colour: a lantern's dark iron, so by day the sun on it adds little to its glow.
const LAMP_HEAD_BASE: [f32; 4] = [0.13, 0.12, 0.11, 1.0];

/// The nature zone's document, `bench/nature/nature.ron` (`sapphire::pipeline::BenchNature`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::pipeline"]
#[serde(deny_unknown_fields)]
pub struct BenchNature {
    /// A cell's side, in metres: the simulation half's (`sapphire_synthetic_zone::nature::CELL_SIZE`).
    pub cell_size: f32,
    /// The ground everywhere no area's is: a surface's stem in `surfaces/`.
    pub ground: String,
    pub areas: Vec<Area>,
    /// The tree models the zone stands, by the trees part's species and ages (`bench/trees/`).
    pub trees: Vec<TreeKind>,
    /// Half the width kept clear of trees and grass along every walk, in metres.
    pub corridor: f32,
    pub walks: Vec<WalkRail>,
    /// The day the zone names: a timeline document in `bench/nature/`.
    pub day: String,
    /// The zone's weather plan; its `states` is a weather document in `bench/nature/`.
    pub weather_plan: ZoneWeatherPlan,
    #[serde(default)]
    pub wind: Option<ZoneWind>,
    #[serde(default)]
    pub fog: Option<ZoneFog>,
    /// The zone's fog volumes (M6 V2), each `position.y` metres over the terrain at its `x, z`: the valley's
    /// mist.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fog_volumes: Vec<ZoneFogVolume>,
    /// The zone's lights (M6 V3), each `position.y` metres over the terrain at its `x, z`: the cave's torches.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lights: Vec<Light>,
    pub probe_grid: NatureGrid,
    /// The zone's reflection probes; every water body's (`lake`, `river`, `frozen_pond`) among them.
    pub reflections: Vec<ReflectionProbe>,
    /// The kinds of ground its footsteps hear (M6 W13c), written into the zone as they are: each terrain layer's by
    /// its ground's stem (the layer's name in the table), and the clearing's collided ground's. Presentation alone,
    /// so no digest reads it; optional, so a document naming none reads as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surfaces: Option<ZoneSurfaces>,
    pub presets: Presets<NatureScale>,
}

impl Versioned for BenchNature {
    /// 1: M6 W1. 2: M6 W13a, the hills and each area's rectangle and shape moved into the simulation's code
    /// (`sapphire_synthetic_zone::nature::land`), since the zone stands on its terrain.
    /// 3: M6 V3, the zone's `lights`. 4: M6 G11, the meadow's grass is the foliage document's, so `grass`, W1's
    /// tufts, is gone, and `grass_spacing` is `cover_spacing`.
    const VERSION: u32 = 4;
}

/// A named area of the zone: a rectangle a later package fills, plain ground until then. Its rectangle and how
/// it shapes the land are the simulation's ([`land::AREAS`], by its name, in the same order); what it's drawn
/// with and what grows in it are here.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
    pub name: String,
    /// What fills it, and when: said in the report and the docs.
    pub about: String,
    /// Its ground: a surface's stem in `surfaces/`, and its terrain's layer.
    pub ground: String,
    /// Whether the forest's trees stand in it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub forest: bool,
}

/// A tree model the zone stands: a species of the trees part, at each of `ages`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeKind {
    pub species: String,
    pub ages: Vec<String>,
    /// Those of `ages` drawn as impostors past the last level (M6 W16): six at most over the zone's trees.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub impostors: Vec<String>,
}

/// A rail through the zone, its points `(x, z)`: the terrain gives each its height.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WalkRail {
    pub name: String,
    pub points: Vec<[f32; 2]>,
    /// Whether trees and grass keep clear of it: a rail over open ground, which an overlook isn't.
    #[serde(default = "yes")]
    pub corridor: bool,
    /// How far over the terrain the rail runs, in metres: 0 on the ground, an overlook's eye above the canopy.
    #[serde(default)]
    pub lift: f32,
}

fn yes() -> bool {
    true
}

/// The zone's ambient probe grid: a [`ProbeGridDocument`]'s settings over a box of the zone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatureGrid {
    /// Least `(x, z)` and greatest, in metres.
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub floor: f32,
    pub top: f32,
    pub visibility: PerCook<ShOrder>,
    pub rays: PerCook<u32>,
    pub surfel_rays: u32,
    pub surfel_spacing: f32,
    pub bounces: u32,
    pub bounce_strength: f32,
}

/// What a preset makes of the zone.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NatureScale {
    /// Texels on a side of every ground map.
    pub texture_size: u32,
    /// Metres between the forest's trees, between the meadow's, and the spacing the forest's bushes, ferns and
    /// flowers thin with. Grass is every preset's, as it's placed at run time and no cook holds it.
    pub forest_spacing: f32,
    pub meadow_spacing: f32,
    pub cover_spacing: f32,
    /// Terrain quads along a cell's side.
    pub tile_quads: u32,
    /// The probe grid's bricks' spacing, in metres, on each cook: `ci` proves the route with a coarse grid and
    /// small tiles, the budget measures at the detail a game ships.
    pub probe_spacing: PerCook<f32>,
}

/// Generates the nature zone from the documents in `dir` (`bench/nature/`) at `preset`'s scale, the same for
/// every cook.
pub fn generate(dir: &Path, preset: Preset, _cook: Cook) -> Result<Vec<Source>, BenchError> {
    let document_path = dir.join("nature.ron");
    let nature: BenchNature = read_document(&document_path)?;
    let scale = *nature.presets.get(preset);
    let invalid = |why: String| BenchError::Invalid { path: document_path.clone(), why };
    check(&nature, scale).map_err(|why| invalid(format!("{preset}: {why}")))?;
    let mut sources = Vec::new();
    let grounds = grounds(&dir.join("surfaces"), scale.texture_size, &mut sources)?;
    let ground = |stem: &str| {
        grounds
            .get(stem)
            .map(|ground| ground.material)
            .ok_or_else(|| invalid(format!("no surface `surfaces/{stem}.ptex.ron`")))
    };
    let (terrain_id, mesh_rows) =
        terrain_sources(&nature, scale.tile_quads, &grounds, &mut sources).map_err(invalid)?;

    // The cell meshes, a mesh a cell, each drawing its area's ground: what the probe grid bakes against, and
    // what the terrain is measured against.
    let mut instances = Vec::new();
    let mut terrain = Vec::new();
    let [half_x, half_z] = simulation::HALF_EXTENT;
    for CellMesh { middle, path, bytes } in mesh_rows.into_iter().flatten() {
        let settings = MeshSettings {
            lods: LodSettings::none(),
            materials: BTreeMap::from([(GROUND_SLOT.to_owned(), ground(nature.ground_at(middle))?)]),
            ..MeshSettings::default()
        };
        sources.push(Source::asset(&path, bytes, ImportSettings::Gltf(settings)));
        let instance = Instance {
            id: String::new(),
            mesh: asset_id(PART, &path),
            at: [middle[0], 0.0, middle[1]],
            turn: 0.0,
            rotation: None,
            scale: [1.0; 3],
            backdrop: false,
            colliders: Vec::new(),
            floats: None,
            far: false,
        };
        terrain.push((middle, instance.mesh));
        instances.push(instance);
    }

    // The remaining lookups are sparse.
    let land = Land::DIRECT;

    // The far ring (M6 W22, [`ring`]): its sectors and islands in the backdrop, over a palette of its own.
    ring_sources(&mut sources, &mut instances)?;
    // The zone's rocks (M6 W22): the cover's stones and outcrops where the simulation stands them.
    instances.extend(rock_instances(dir)?);

    // The walks, each point at the terrain's height.
    let walks: Vec<Spline> = nature
        .walks
        .iter()
        .map(|walk| Spline {
            name: walk.name.clone(),
            points: land.rail(&walk.points, walk.lift),
            closed: false,
        })
        .collect();
    // The walk's lamps (M6 V10), and the scale cues (M6 W22b), which keep the lamps' spots clear.
    let lamps = walk_lamps(&nature, &land);
    let cues = scale_cues(&nature, &lamps);
    // Where nothing scattered stands: water, the clearing's flat ground, a walk's corridor, a rock, a cue, the zone's
    // edge.
    let kept_clear = corridors(&nature);
    let open = |at: [f32; 2]| {
        nature.open_at(at, &kept_clear)
            && cues.from(at) > CUE_TREE_CLEAR
            && at[0].abs() < half_x - 4.0
            && at[1].abs() < half_z - 4.0
    };

    // Trees: dense in the forest's areas, sparse in no area at all.
    let models: Vec<AssetId> = nature
        .trees
        .iter()
        .flat_map(|kind| {
            kind.ages
                .iter()
                .map(move |age| asset_id(super::trees::PART, &format!("{0}/{0}_{age}.glb", kind.species)))
        })
        .collect();
    // The forest's are its foliage document's (M6 G2b, [`forest`]), which the scatter cook places.
    let mut trees = Vec::new();
    trees.extend(
        scatter([-half_x, -half_z], [half_x, half_z], scale.meadow_spacing, 0x6d65_6164, &open)
            .into_iter()
            .filter(|&(at, _)| !nature.areas.iter().any(|area| area.contains(at))),
    );
    if trees.len() > MAX_SCATTERED {
        return Err(invalid(format!("{preset}: {} trees: at most {MAX_SCATTERED}", trees.len())));
    }
    let stand = |mesh: AssetId, (at, roll): ([f32; 2], u32)| Instance {
        id: String::new(),
        mesh,
        at: [at[0], land.height(at), at[1]],
        turn: (roll % 24) as f32 * 15.0,
        rotation: None,
        scale: [1.0; 3],
        backdrop: false,
        colliders: Vec::new(),
        floats: None,
        far: false,
    };
    let tree_instances: Vec<Instance> = trees
        .iter()
        .map(|&(at, roll)| stand(models[noise::hash(roll) as usize % models.len()], (at, roll)))
        .collect();
    instances.extend(tree_instances.iter().cloned());
    // The floaters (M6 H5): on the lake, the river and the sea, each its own mesh.
    let (floater_sources, floater_instances) = floaters::floaters(&ground)?;
    sources.extend(floater_sources);
    instances.extend(floater_instances);
    for (path, document) in WATER {
        sources.push(Source::asset(
            path,
            document.to_vec(),
            ImportSettings::Material(MaterialSettings::default()),
        ));
    }

    // The walk lamps (M6 V10b, V10c): a glowing head about each lamp's light, in its own emissive material, hung
    // from an iron post's arm.
    for (path, material) in
        [(LAMP_HEAD_MATERIAL, lamp_head_material()), (LAMP_IRON_MATERIAL, lamp_iron_material())]
    {
        sources.push(Source::asset(
            path,
            document_bytes(&material),
            ImportSettings::Material(MaterialSettings::default()),
        ));
    }
    for (path, what, pieces) in [
        (LAMP_PREFAB, "A walk lamp's head and arm", &lamp_pieces()[..]),
        (LAMP_POST_PREFAB, "A walk lamp's post", &lamp_post_pieces()),
        (LAMP_FOOT_PREFAB, "A walk lamp's footing", &lamp_foot_pieces()),
    ] {
        // Each binds the slots its pieces use, as a sidecar may bind no slot its assembly lacks.
        let materials = pieces
            .iter()
            .map(|&(_, _, slot)| {
                let material = if slot == "glow" { LAMP_HEAD_MATERIAL } else { LAMP_IRON_MATERIAL };
                (slot.to_owned(), asset_id(PART, material))
            })
            .collect();
        sources.push(Source::uncooked(
            path,
            boxes_assembly(what, pieces),
            ImportSettings::Assembly(MeshSettings { materials, ..MeshSettings::default() }),
        ));
    }

    // The forest's marker: a stone block at its middle, merged into its cell, which G10's vines hang on; the cave's
    // mound has the cave there (M6 V3), and the other areas none since their fills came (M6 W22).
    for (path, bytes) in [(MARKER_PREFAB, marker_prefab()), (CAVE_PREFAB, cave_prefab())] {
        sources.push(Source::uncooked(
            path,
            bytes,
            ImportSettings::Assembly(MeshSettings {
                materials: BTreeMap::from([("stone".to_owned(), ground("rock")?)]),
                ..MeshSettings::default()
            }),
        ));
    }
    let placed = |prefab: &str, at: [f32; 3]| Placement {
        id: String::new(),
        prefab: asset_id(PART, prefab),
        at,
        turn: 0.0,
        rotation: None,
        scale: [1.0; 3],
        materials: BTreeMap::new(),
        backdrop: false,
        split: None,
        colliders: Vec::new(),
    };
    let mut placements: Vec<Placement> = nature
        .areas
        .iter()
        .filter_map(|area| {
            let middle = area.middle();
            let prefab = match area.name.as_str() {
                CAVE => CAVE_PREFAB,
                MARKED => MARKER_PREFAB,
                _ => return None,
            };
            Some(placed(prefab, [middle[0], land.height(middle), middle[1]]))
        })
        .collect();
    // The pit under the terrain's cut at the cave mound's foot (M6 W13c), lined with rock, merged into its cell.
    sources.push(Source::uncooked(
        PIT_PREFAB,
        pit_prefab(),
        ImportSettings::Assembly(MeshSettings {
            materials: BTreeMap::from([("stone".to_owned(), ground(SLOPE_GROUND)?)]),
            ..MeshSettings::default()
        }),
    ));
    let pit = land::PIT.middle();
    placements.push(placed(PIT_PREFAB, [pit[0], 0.0, pit[1]]));
    // A lamp at each walk lamp's light (M6 V10b, V10c): its head about the light, its post beyond it from the walk.
    placements.extend(lamps.iter().flat_map(|lamp| lamp_placements(lamp, &land, &placed)));
    // The scale cues (M6 W22b): the ruins and the fences, each merged into its cell.
    cue_sources(&mut sources, ground("rock")?);
    placements.extend(cues.placements(&land, &placed));

    // The simulation half, as `sapphire_synthetic_zone::nature` builds it, and the look.
    let encounter = asset_id(PART, ENCOUNTER);
    sources.push(Source::asset(
        ENCOUNTER,
        document_bytes(&simulation::encounter()),
        ImportSettings::Encounter(Default::default()),
    ));
    sources.push(Source::asset(
        COLLIDERS,
        document_bytes(&simulation::colliders()),
        ImportSettings::Colliders(ColliderSettings::default()),
    ));
    sources.push(Source::input(DAY, fs::read(dir.join(&nature.day))?));
    sources.push(Source::input(WEATHER, fs::read(dir.join(&nature.weather_plan.states))?));
    for (path, bytes) in AMBIENCES {
        sources.push(Source::asset(path, bytes.to_vec(), ImportSettings::Ambience(AmbienceSettings {})));
    }
    sources.push(Source::input(VOLUME_LOOK, VOLUME_LOOK_BYTES.to_vec()));
    let zone = ZoneDocument {
        grid: Grid { cell_size: nature.cell_size },
        placements,
        instances,
        lights: nature
            .lights
            .iter()
            .map(|light| {
                let [x, lift, z] = light.position;
                Light { position: [x, land.height([x, z]) + lift, z], ..light.clone() }
            })
            .chain(lamps.into_iter().map(|lamp| lamp.light))
            .collect(),
        probes: Some(asset_id(PART, PROBES)),
        reflections: nature.reflections.clone(),
        day: Some(DAY.to_owned()),
        rigs: None,
        // The app's sky: see the module docs' "The look".
        sky: None,
        wind: nature.wind,
        weather: None,
        fog: nature.fog,
        froxels: None,
        colliders: Some(asset_id(PART, COLLIDERS)),
        spawners: simulation::spawners(),
        triggers: simulation::triggers(),
        checkpoints: simulation::checkpoints(),
        splines: walks,
        navigation: None,
        encounters: vec![encounter],
        exits: Vec::new(),
        ambient: None,
        // Each lake and river reflects its probe; the sea (M6 H1b) the sky, as a zone's sea has no probe placed.
        water: simulation::water()
            .into_iter()
            .map(|body| WaterBody {
                probe: (body.name != simulation::SEA).then(|| body.name.clone()),
                material: match body.name.as_str() {
                    "lake" => Some(asset_id(PART, LAKE_MATERIAL)),
                    "river" => Some(asset_id(PART, RIVER_MATERIAL)),
                    "frozen_pond" => Some(asset_id(PART, POND_MATERIAL)),
                    simulation::SEA => Some(asset_id(PART, SEA_MATERIAL)),
                    other => unreachable!("the land has no water named {other}"),
                },
                ..body
            })
            .collect(),
        rooms: Vec::new(),
        weather_plan: Some(ZoneWeatherPlan { states: WEATHER.to_owned(), ..nature.weather_plan.clone() }),
        foliage: Some(asset_id(PART, forest::FOREST)),
        volumes: ambience_volumes(),
        terrain: Some(terrain_id),
        wind_volumes: Vec::new(),
        fog_volumes: nature
            .fog_volumes
            .iter()
            .map(|volume| {
                let [x, lift, z] = volume.position;
                ZoneFogVolume { position: [x, land.height([x, z]) + lift, z], ..volume.clone() }
            })
            .collect(),
        surfaces: nature.surfaces.clone(),
        anchors: Vec::new(),
        props: Vec::new(),
        sounds: None,
        effects: placed_effects(&nature, &land),
        ambience: None,
        shelter: false,
        layers: Vec::new(),
    }
    .with_place_ids();
    zone.check().map_err(|error| invalid(format!("{preset}: the zone it makes: {error}")))?;
    sources.push(Source::asset(
        PROBES,
        document_bytes(&probe_grid(&nature.probe_grid, scale.probe_spacing, &terrain, &tree_instances)),
        ImportSettings::ProbeGrid(ProbeGridSettings::default()),
    ));
    sources.push(Source::asset(
        forest::FOREST,
        document_bytes(&forest::document(&nature, scale)),
        ImportSettings::Foliage(FoliageDocumentSettings::default()),
    ));
    sources.push(Source::asset(ZONE, document_bytes(&zone), ImportSettings::Zone(ZoneSettings::default())));
    Ok(sources)
}

/// The far ring's sources (M6 W22, [`ring`]): its palette, its material, and each piece a mesh with one coarser
/// level for the phones (its border locked, so neighbours meet there too), placed in the backdrop at its middle.
fn ring_sources(sources: &mut Vec<Source>, instances: &mut Vec<Instance>) -> Result<(), BenchError> {
    let palette = asset_id(PART, ring::PALETTE);
    sources.push(Source::asset(
        ring::PALETTE,
        ring::palette_png()?,
        ImportSettings::Texture(TextureSettings {
            class: TextureClass::Color(ColorSettings::default()),
            max_size: MaxSize::NONE,
        }),
    ));
    let material = ring_material(palette);
    material
        .validate()
        .map_err(|error| BenchError::Invalid { path: ring::MATERIAL.into(), why: format!("{error:#}") })?;
    sources.push(Source::asset(
        ring::MATERIAL,
        document_bytes(&material),
        ImportSettings::Material(MaterialSettings::default()),
    ));
    let lods = LodSettings::new(vec![LodLevel { triangle_ratio: RING_COARSE, max_error: RING_ERROR }], 1)
        .expect("one level, skipped on the phones")
        .lock_border(true);
    for piece in ring::pieces() {
        let (bytes, middle) = ring::glb(&piece.geometry);
        let settings = MeshSettings {
            lods: lods.clone(),
            materials: BTreeMap::from([(ring::SLOT.to_owned(), asset_id(PART, ring::MATERIAL))]),
            ..MeshSettings::default()
        };
        sources.push(Source::asset(&piece.path, bytes, ImportSettings::Gltf(settings)));
        instances.push(Instance {
            id: String::new(),
            mesh: asset_id(PART, &piece.path),
            at: middle,
            turn: 0.0,
            rotation: None,
            scale: [1.0; 3],
            backdrop: true,
            colliders: Vec::new(),
            floats: None,
            far: false,
        });
    }
    Ok(())
}

/// The ring's coarser level: this share of a sector's triangles, within this share of its extent (about 4 m on a
/// near sector, 10 m on a far one): what the phones draw.
const RING_COARSE: f32 = 0.4;
const RING_ERROR: f32 = 0.004;

/// The ring's look: the look-dev town's mountains' environment material, over the ring's palette, its distance
/// stylization starting where the ring does and desaturating as the zone's grounds do (W20's).
fn ring_material(palette: AssetId) -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: [1.0; 4],
        base_color_map: Some(palette),
        roughness: 0.95,
        roughness_range: [0.5, 1.0],
        specular_clamp: 0.0,
        wrap: 0.35,
        terminator: Terminator { width: 0.12, growth: 0.0002, band: None },
        shadow_tint: [1.0, 1.05, 1.15],
        distance: DistanceStylization { start: 300.0, end: 3200.0, desaturation: tree::DESATURATION },
        ..EnvironmentMaterial::default()
    }
}

/// The zone's rocks (M6 W22, `sapphire_synthetic_zone::nature::ROCKS`): each its cover species' variant (`bench/cover/`,
/// beside `dir`), scaled to its width, its foot where the simulation stands it: the river's stones in their cells,
/// the outcrops in the backdrop with the far ring, landmarks seen from across the zone that a measure leaves out
/// with it (`--far-land off`). The far outcrops are far dressing (M6 W22b, [`far_rock`]), which Mobile-Low leaves out,
/// so it draws fewer rocks.
fn rock_instances(dir: &Path) -> Result<Vec<Instance>, BenchError> {
    let cover = dir.parent().unwrap_or(dir).join(super::cover::PART);
    let species = super::cover::species(&cover)?;
    simulation::ROCKS
        .iter()
        .map(|rock| {
            let invalid = || BenchError::Invalid {
                path: cover.join("cover.ron"),
                why: format!(
                    "rock `{}` is drawn as `{}`'s `{}`, which isn't there",
                    rock.name, rock.species, rock.variant
                ),
            };
            let kind = species.iter().find(|kind| kind.name == rock.species).ok_or_else(invalid)?;
            let variant =
                kind.variants.iter().position(|variant| variant.name == rock.variant).ok_or_else(invalid)?;
            let scale = rock.width / kind.variants[variant].size;
            Ok(Instance {
                id: String::new(),
                mesh: asset_id(super::cover::PART, &super::cover::model_path(kind, variant)),
                at: [rock.at[0], rock.foot(), rock.at[1]],
                turn: rock.turn,
                rotation: None,
                scale: [scale; 3],
                backdrop: rock.species == OUTCROP,
                colliders: Vec::new(),
                floats: None,
                far: far_rock(rock),
            })
        })
        .collect()
}

/// Whether a rock is far dressing Mobile-Low leaves out (M6 W22b, [`Instance::far`]): an outcrop that no
/// body meets (the falls' two collide, beside the walk), each standing 40 m or more from every walk (the nearest,
/// `valley_south`, 42 m from the valley's): the landmarks, the valley's terraces' and the coast's points'.
fn far_rock(rock: &simulation::Rock) -> bool {
    rock.species == OUTCROP && !rock.collides
}

/// The world's effects the zone places (M6 N10, N9's placements), so `nature-storm-effects` measures placements:
/// embers (`ember_drift`) at a camp beside each of the nature walk's inner bends, [`CAMP_SIDE`] west of the rail (east
/// where west is water), and at each corner of the clearing's fight, [`BRAZIER_REACH`] out on its flat ground; and the
/// river's mist on its west bank, [`MIST_SIDE`] east of the walk's second bend (west where east is water), N11's
/// `mist_bank` (M6 N16), which wraps nowhere: `nature-storm-effects`' walk passes it close enough to draw it whole on
/// every tier, and stops it behind on the three below Desktop-High, whose 140 m line lies past the unit's end. Each
/// looped, all day. The same preset lies over the valley's floor at dawn (M6 N16), a bank either side of the `valley`
/// rail at each of [`VALLEY_BANKS`], [`VALLEY_SIDE`] off it so a walker passes between them and through none. A bank
/// stands [`MIST_HEIGHT`] over the ground, lying along the zone's wind. No spray stands at a fall: H3b's sites fire it
/// through the world's effects. Every preset places the same.
fn placed_effects(nature: &BenchNature, land: &Land) -> Vec<EffectPlacement> {
    let at = |effect: &str, [x, z]: [f32; 2]| EffectPlacement {
        id: String::new(),
        effect: effect.to_owned(),
        position: [x, land.height([x, z]), z],
        turn: 0.0,
        rotation: None,
        hours: None,
        looped: true,
        backdrop: false,
    };
    // A bank lies along its own +X, turned to the zone's wind, so it creeps the way the wind would take it.
    let wind = nature.wind.as_ref().map_or([1.0, 0.0, 0.0], |wind| wind.direction);
    let along = det::atan2(-wind[2], wind[0]).to_degrees();
    let bank = |site: [f32; 2]| {
        let on_ground = at(MIST, site);
        let [x, y, z] = on_ground.position;
        EffectPlacement { position: [x, y + MIST_HEIGHT, z], turn: along, ..on_ground }
    };
    let walk =
        nature.walks.iter().find(|walk| walk.name == WALK).expect("`check` holds the walk to be there");
    let bends = &walk.points[1..walk.points.len().saturating_sub(1)];
    let camps = bends.iter().map(|&[x, z]| {
        let west = [x - CAMP_SIDE, z];
        if land.water_reach(west) > WATER_CLEAR { west } else { [x + CAMP_SIDE, z] }
    });
    let [x, z] = simulation::CLEARING;
    let braziers = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)]
        .map(|(east, south)| [x + east * BRAZIER_REACH, z + south * BRAZIER_REACH]);
    let mist = bends.get(1).map(|&[x, z]| {
        let east = [x + MIST_SIDE, z];
        bank(if land.water_reach(east) > WATER_CLEAR { east } else { [x - MIST_SIDE, z] })
    });
    let dawn = VALLEY_BANKS.into_iter().flat_map(|[x, z]| {
        // The rail runs south-east there, so its sides are north-east and south-west.
        let side = VALLEY_SIDE * std::f32::consts::FRAC_1_SQRT_2;
        [[x + side, z + side], [x - side, z - side]]
            .map(|site| EffectPlacement { hours: Some(DAWN), ..bank(site) })
    });
    let embers = camps.chain(braziers).map(|site| at(EMBERS, site));
    embers.chain(mist).chain(dawn).collect()
}

/// The embers the nature zone places (M6 N10): the world's library's.
const EMBERS: &str = "ember_drift";
/// The zone's mist (M6 N16), N11's bank: a stateless emitter of the world's library that wraps nowhere, so it thins
/// and stops by its distance from the eye as any placement does.
const MIST: &str = "mist_bank";
/// How far over the ground a bank's middle stands, in metres: its sheets are up to 1.6 m tall and thin toward their
/// edges, and the phones fade none into the ground, nor hold its height closer than 2 m apart.
const MIST_HEIGHT: f32 = 0.8;
/// Where along the `valley` rail the dawn's banks stand, a pair at each, and how far off the rail to each side, in
/// metres.
const VALLEY_BANKS: [[f32; 2]; 2] = [[584.0, -424.0], [632.0, -472.0]];
const VALLEY_SIDE: f32 = 12.0;
/// The hours the valley's banks lie in: from before dawn until the day has burnt them off.
const DAWN: Hours = Hours { from: 4.0, to: 9.0 };
/// How far a camp stands to the side of the walk's rail, in metres.
const CAMP_SIDE: f32 = 6.0;
/// How far out from the clearing's middle its braziers stand along X and Z, in metres: inside its flat ground.
const BRAZIER_REACH: f32 = 30.0;
/// How far east of the walk's second bend the river's mist stands, in metres: between the rail and the river's west
/// bank, near enough that Mobile-Low's 30 m line draws it whole as the walk passes (all its slots at the walk's p95).
const MIST_SIDE: f32 = 20.0;

/// What a document can be wrong about that serde can't see.
fn check(nature: &BenchNature, scale: NatureScale) -> Result<(), String> {
    if nature.cell_size != simulation::CELL_SIZE {
        return Err(format!("`cell_size` is the simulation half's, {} m", simulation::CELL_SIZE));
    }
    let names: Vec<&str> = nature.areas.iter().map(|area| area.name.as_str()).collect();
    let land: Vec<&str> = land::AREAS.iter().map(|area| area.name).collect();
    if names != land {
        return Err(format!("`areas` are the land's, {land:?}, in its order"));
    }
    let [half_x, half_z] = simulation::HALF_EXTENT;
    if nature.trees.is_empty() || nature.trees.iter().any(|kind| kind.ages.is_empty()) {
        return Err("`trees` names at least one species, each at an age".to_owned());
    }
    for tree in &nature.trees {
        for (index, age) in tree.impostors.iter().enumerate() {
            if !tree.ages.contains(age) || tree.impostors[..index].contains(age) {
                return Err(format!(
                    "tree `{}` impostors[{index}] `{age}` must name a distinct age from {:?}",
                    tree.species, tree.ages
                ));
            }
        }
    }
    if !nature.walks.iter().any(|walk| walk.name == WALK) {
        return Err(format!("`walks` has no `{WALK}`, the nature walk's"));
    }
    for walk in &nature.walks {
        if walk.points.len() < 2 {
            return Err(format!("walk `{}` has fewer than two points", walk.name));
        }
        for &point in &walk.points {
            if point[0].abs() >= half_x || point[1].abs() >= half_z {
                return Err(format!("walk `{}` leaves the zone at {point:?}", walk.name));
            }
        }
    }
    let NatureScale {
        texture_size,
        forest_spacing,
        meadow_spacing,
        cover_spacing,
        tile_quads,
        probe_spacing,
    } = scale;
    if !(1..=64).contains(&tile_quads) {
        return Err("`tile_quads` is 1 to 64".to_owned());
    }
    // A cell mesh's cut is drawn a sample at a time (M6 W13c), so its quads are whole samples.
    if (nature.cell_size / tile_quads as f32 / SPACING).fract() != 0.0 {
        return Err(format!("`tile_quads` divides a {} m cell into whole metres", nature.cell_size));
    }
    if [probe_spacing.desktop, probe_spacing.mobile].iter().any(|spacing| !(1.0..=32.0).contains(spacing)) {
        return Err("`probe_spacing` is 1 to 32 m".to_owned());
    }
    if !texture_size.is_power_of_two() || !(64..=4096).contains(&texture_size) {
        return Err("`texture_size` is a power of two from 64 to 4,096".to_owned());
    }
    if [forest_spacing, meadow_spacing, cover_spacing].iter().any(|spacing| !(1.0..=512.0).contains(spacing))
    {
        return Err("every spacing is 1 to 512 m".to_owned());
    }
    for body in simulation::water().iter().filter(|body| body.name != simulation::SEA) {
        if !nature.reflections.iter().any(|probe| probe.name == body.name) {
            return Err(format!("`reflections` has no `{}`, which the water body reflects", body.name));
        }
    }
    Ok(())
}

impl Area {
    /// Its rectangle and shape: the land's area of its name ([`check`] holds every area to one).
    fn land(&self) -> &'static land::Area {
        land::AREAS
            .iter()
            .find(|area| area.name == self.name)
            .expect("every area is checked to be the land's")
    }

    fn contains(&self, at: [f32; 2]) -> bool {
        self.land().contains(at)
    }

    fn middle(&self) -> [f32; 2] {
        self.land().middle()
    }
}

impl BenchNature {
    /// [`check`] requires the document's areas in land order. Look up the rectangle directly,
    /// without resolving each area's name again at every metre.
    fn area_at(&self, at: [f32; 2]) -> Option<&Area> {
        land::AREAS.iter().position(|area| area.contains(at)).map(|index| &self.areas[index])
    }

    /// The ground at `at`: its area's, else the zone's.
    fn ground_at(&self, at: [f32; 2]) -> &str {
        self.area_at(at).map_or(&self.ground, |area| &area.ground)
    }

    /// Whether grass may grow at `at`: clear of the water and of `corridors`, the walks that keep one.
    fn dry_and_clear(&self, at: [f32; 2], corridors: &[&WalkRail]) -> bool {
        land::water_reach(at) > WATER_CLEAR
            && corridors.iter().all(|walk| from_polyline(at, &walk.points) >= self.corridor)
    }

    /// Whether a tree may stand at `at`: clear of the water, of the clearing's flat ground, of `corridors`, the
    /// walks that keep one, and of every rock by its crown's reach (M6 W22b).
    fn open_at(&self, at: [f32; 2], corridors: &[&WalkRail]) -> bool {
        self.dry_and_clear(at, corridors)
            && (at[0] - simulation::CLEARING[0]).abs().max((at[1] - simulation::CLEARING[1]).abs())
                > simulation::FLAT_HALF + 4.0
            && from_rocks(at) > ROCK_CROWN
    }
}

/// The walks plants keep clear of.
fn corridors(nature: &BenchNature) -> Vec<&WalkRail> {
    nature.walks.iter().filter(|walk| walk.corridor).collect()
}

/// The land, as the simulation's code has it ([`land`]), and what the generator makes of it.
struct Land {
    /// Metres on X currently held, each a full column from north to south.
    columns: std::ops::Range<i32>,
    heights: Vec<f32>,
}

impl Land {
    /// Sparse queries (a walk alone) need no grid.
    const DIRECT: Self = Self { columns: 0..0, heights: Vec::new() };

    /// Tiles come in ascending X, then Z. Keep the cell's columns and enough on either side for
    /// both the tint and the mesh normals. Carry the overlap forward before sampling new metres.
    fn sample_column(&mut self, cell_x: i32, quads: u32) {
        let [w, h] = simulation::HALF_EXTENT.map(|half| half as i32);
        let size = simulation::CELL_SIZE as i32;
        let reach = CURVE_REACH.max(simulation::CELL_SIZE / quads as f32) as i32;
        let columns = (cell_x * size - reach).max(-w)..((cell_x + 1) * size + reach + 1).min(w + 1);
        if self.columns == columns {
            return;
        }
        let depth = (2 * h + 1) as usize;
        let mut next = columns.start;
        if self.columns.contains(&columns.start) {
            let skip = (columns.start - self.columns.start) as usize * depth;
            self.heights.copy_within(skip.., 0);
            next = self.columns.end.min(columns.end);
        }
        self.heights.truncate((next - columns.start) as usize * depth);
        self.heights.reserve_exact((columns.end - next) as usize * depth);
        for x in next..columns.end {
            for z in -h..=h {
                self.heights.push(land::height([x as f32, z as f32]));
            }
        }
        self.columns = columns;
    }

    /// How far `at` is outside the nearest water body's edge, in metres: negative inside one.
    fn water_reach(&self, at: [f32; 2]) -> f32 {
        land::water_reach(at)
    }

    /// The terrain's height at `at`, in metres. Walks can fall between samples, and gradients
    /// across the border need the land beyond it. Neither rounds to a grid point.
    fn height(&self, at: [f32; 2]) -> f32 {
        let h = simulation::HALF_EXTENT[1] as i32;
        let [x, z] = at.map(|v| v as i32);
        if self.columns.contains(&x)
            && (-h..=h).contains(&z)
            && [x as f32, z as f32].map(f32::to_bits) == at.map(f32::to_bits)
        {
            self.heights[((x - self.columns.start) * (2 * h + 1) + z + h) as usize]
        } else {
            land::height(at)
        }
    }

    /// The terrain's normal at `at`, from the heights a step either side.
    fn normal(&self, at: [f32; 2], step: f32) -> [f32; 3] {
        let dx = self.height([at[0] + step, at[1]]) - self.height([at[0] - step, at[1]]);
        let dz = self.height([at[0], at[1] + step]) - self.height([at[0], at[1] - step]);
        let n = [-dx, 2.0 * step, -dz];
        let length = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        n.map(|v| v / length)
    }

    /// The tile about `middle`, `size` metres on a side in `quads` quads each way, as a GLB in the tile's space:
    /// UVs in metres over four, so its ground tiles every 4 m across tile edges.
    fn tile(&self, middle: [f32; 2], size: f32, quads: u32) -> Vec<u8> {
        glb("tile", &[(GROUND_SLOT, &self.tile_geometry(middle, size, quads))])
    }

    /// [`Self::tile`]'s geometry, the cut's squares left out (M6 W13c).
    fn tile_geometry(&self, middle: [f32; 2], size: f32, quads: u32) -> Geometry {
        let step = size / quads as f32;
        let mut geometry = Geometry::default();
        for j in 0..=quads {
            for i in 0..=quads {
                let (x, z) = (i as f32 * step - size * 0.5, j as f32 * step - size * 0.5);
                let world = [middle[0] + x, middle[1] + z];
                geometry.positions.push([x, self.height(world), z]);
                geometry.normals.push(self.normal(world, step));
                geometry.uvs.push([world[0] * 0.25, world[1] * 0.25]);
            }
        }
        let row = quads + 1;
        for j in 0..quads {
            for i in 0..quads {
                let at = j * row + i;
                let corner =
                    [middle[0] + i as f32 * step - size * 0.5, middle[1] + j as f32 * step - size * 0.5];
                if meets_pit(corner, step) {
                    cut_quad(&mut geometry, [at, at + 1, at + row, at + row + 1], corner, step);
                } else {
                    // Counter-clockwise seen from above.
                    geometry.indices.extend([at, at + row, at + 1, at + 1, at + row, at + row + 1]);
                }
            }
        }
        geometry
    }

    /// A rail through `points`, laid every [`WALK_STEP`] metres or less, each point at the terrain's height.
    fn rail(&self, points: &[[f32; 2]], lift: f32) -> Vec<[f32; 3]> {
        let mut rail = Vec::new();
        for leg in points.windows(2) {
            let steps = (distance(leg[0], leg[1]) / WALK_STEP).ceil().max(1.0) as u32;
            for step in 0..steps {
                let t = step as f32 / steps as f32;
                let at = [leg[0][0] + (leg[1][0] - leg[0][0]) * t, leg[0][1] + (leg[1][1] - leg[0][1]) * t];
                rail.push([at[0], self.height(at) + lift, at[1]]);
            }
        }
        let last = points[points.len() - 1];
        rail.push([last[0], self.height(last) + lift, last[1]]);
        rail
    }
}

/// The same terrain-following points as a generated nature walk, without building the
/// rest of the zone. Used by the stage's day test to drive its actual camera.
pub fn walk_points(dir: &Path, name: &str) -> Result<Vec<[f32; 3]>, BenchError> {
    let path = dir.join("nature.ron");
    let nature: BenchNature = read_document(&path)?;
    let walk =
        nature.walks.iter().find(|walk| walk.name == name && walk.points.len() >= 2).ok_or_else(|| {
            BenchError::Invalid { path, why: format!("missing walk {name:?} or too few points") }
        })?;
    Ok(Land::DIRECT.rail(&walk.points, walk.lift))
}

/// A walk lamp (M6 V10): its light, and how its post's prefab turns about +Y so the post stands beyond the light
/// from the walk (M6 V10c), in degrees.
struct WalkLamp {
    light: Light,
    turn: f32,
}

/// The lamps along the nature walk (M6 V10): one every [`LAMP_SPACING`] metres of the [`WALK`] rail, to its left,
/// a warm spot straight down that lights by night ([`walk_lamp`]), two of every three with a beam in the air under
/// it. Each hangs in a small glowing head (M6 V10b) from an arm on a post (M6 V10c, [`lamp_placements`]) standing
/// [`LAMP_POST_OUT`] further from the walk, turned so: the prefab's +X is the walk's left there. A lamp whose light or
/// post would stand on the clearing's flat ground or within 4 m of it (the fight's ground, where no tree stands and
/// a post, having no collider, mustn't), or whose post would stand within [`LAMP_WALK_CLEAR`] of any walk's rail,
/// slides along the walk to the nearest clear spot, a metre at a time, up to [`LAMP_SLIDE`] either way and no
/// nearer than [`LAMP_GAP`] to the lamp before on its side; with none on the left, it stands so on the right. The
/// clearing's two stand where the walk comes to it, one either side, where the `all` walk sees their beams, and the
/// one the `day` walk crosses a few metres on. Which lamps have a beam follows their places
/// along the walk, not which were kept. The beam's [`LAMP_BEAM`] keeps its end above flat ground; ground sloping
/// past about 8° rises into its far cap's footprint on the uphill side. Plain arithmetic on the rail's points and
/// [`det`]'s, so every machine places them alike; without the walk there are none.
fn walk_lamps(nature: &BenchNature, land: &Land) -> Vec<WalkLamp> {
    let Some(walk) = nature.walks.iter().find(|walk| walk.name == WALK) else { return Vec::new() };
    let rail = &walk.points;
    let length: f32 = rail.windows(2).map(|leg| distance(leg[0], leg[1])).sum();
    // A lamp's light and post `along` metres down the rail on its left (`side` 1) or right (−1), and its turn, if
    // both stand clear.
    let spot = |along: f32, side: f32| {
        let (on, left) = rail_at(rail, along)?;
        let left = [left[0] * side, left[1] * side];
        let at = [on[0] + left[0] * LAMP_SIDE, on[1] + left[1] * LAMP_SIDE];
        let post = [at[0] + left[0] * LAMP_POST_OUT, at[1] + left[1] * LAMP_POST_OUT];
        let clear = nature.walks.iter().all(|walk| from_polyline(post, &walk.points) > LAMP_WALK_CLEAR);
        // A turn of θ about +Y takes +X to (cos θ, −sin θ) in (x, z): the left's when θ is atan2(−left.z, left.x).
        (clear && !on_the_clearing(at) && !on_the_clearing(post))
            .then(|| (at, det::atan2(-left[1], left[0]).to_degrees()))
    };
    let mut lamps = Vec::new();
    // Where along the rail the last lamp on each side stood.
    let mut last = [f32::NEG_INFINITY; 2];
    let mut index = 0;
    while index as f32 * LAMP_SPACING <= length {
        let place = index as f32 * LAMP_SPACING;
        // Its place on the left, then a metre on, a metre back, two on, and so on; failing all, the same on the right.
        let found = [(0, 1.0), (1, -1.0)].into_iter().find_map(|(which, side)| {
            (0..=2 * LAMP_SLIDE as u32)
                .map(|step| {
                    let by = step.div_ceil(2) as f32;
                    if step % 2 == 1 { place + by } else { place - by }
                })
                .filter(|&along| (0.0..=length).contains(&along) && along - last[which] >= LAMP_GAP)
                .find_map(|along| spot(along, side).map(|found| (which, along, found)))
        });
        if let Some((which, along, (at, turn))) = found {
            last[which] = along;
            lamps.push(WalkLamp {
                light: walk_lamp([at[0], land.height(at) + LAMP_HEIGHT, at[1]], index % 3 != 2),
                turn,
            });
        }
        index += 1;
    }
    lamps
}

/// The point `along` metres down `rail` and the rail's left there, seen from above (up × its direction, +Y up),
/// if `along` is on it.
fn rail_at(rail: &[[f32; 2]], along: f32) -> Option<([f32; 2], [f32; 2])> {
    let mut rest = along;
    for leg in rail.windows(2) {
        let length = distance(leg[0], leg[1]);
        if length <= 0.0 {
            continue;
        }
        if rest <= length {
            let direction = [(leg[1][0] - leg[0][0]) / length, (leg[1][1] - leg[0][1]) / length];
            let on = [leg[0][0] + direction[0] * rest, leg[0][1] + direction[1] * rest];
            return Some((on, [direction[1], -direction[0]]));
        }
        rest -= length;
    }
    None
}

/// A walk lamp's light at `position` (M6 V10, retuned by M6 V10c): a warm spot straight down that lights by night,
/// casting no shadow (its post and head stand in it), with a beam in the air under it if `beam`. Public for the
/// renderer's GPU test of its pool's falloff (`terrain::the_walk_lamps_pool_fades_into_the_ground_warm`).
#[must_use]
pub fn walk_lamp(position: [f32; 3], beam: bool) -> Light {
    Light {
        id: String::new(),
        position,
        color: LAMP_COLOR,
        intensity: LAMP_INTENSITY,
        range: LAMP_RANGE,
        shape: LightShape::Spot {
            direction: [0.0, -1.0, 0.0],
            inner_degrees: LAMP_INNER_DEGREES,
            outer_degrees: LAMP_OUTER_DEGREES,
            shadow: false,
        },
        at_night: true,
        backdrop: false,
        flicker: None,
        beam: beam.then_some(LightBeam {
            length: LAMP_BEAM,
            radius: 0.15,
            softness: 0.6,
            strength: LAMP_BEAM_STRENGTH,
        }),
    }
}

/// Whether `at` stands on the clearing's flat ground or within 4 m of it, where nothing is placed in the fight's
/// way.
fn on_the_clearing(at: [f32; 2]) -> bool {
    (at[0] - simulation::CLEARING[0]).abs().max((at[1] - simulation::CLEARING[1]).abs())
        <= simulation::FLAT_HALF + 4.0
}

/// Rec. 709 luminance of linear RGB.
const fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// Linear RGB times `by`.
const fn scaled([r, g, b]: [f32; 3], by: f32) -> [f32; 3] {
    [r * by, g * by, b * by]
}

/// Whether the quad `step` metres a side from `corner` (`(x, z)`, its −X −Z) meets the terrain's cut
/// ([`land::PIT`]), over it or along its rim, even at a corner: each quad holding a sample of the rim is cut.
fn meets_pit(corner: [f32; 2], step: f32) -> bool {
    let pit = land::PIT;
    corner[0] <= pit.max[0]
        && pit.min[0] <= corner[0] + step
        && corner[1] <= pit.max[1]
        && pit.min[1] <= corner[1] + step
}

/// Whether `at` is on the cut or its rim: a sample the field's cut squares share.
fn on_pit(at: [f32; 2]) -> bool {
    let pit = land::PIT;
    (pit.min[0]..=pit.max[0]).contains(&at[0]) && (pit.min[1]..=pit.max[1]).contains(&at[1])
}

/// A cell mesh's quad meeting the cut (M6 W13c), whose corners are `corners` (−X −Z, +X −Z, −X +Z, +X +Z) and
/// whose −X −Z is at `corner`, `step` metres a side, a whole number of samples ([`check`]): drawn as squares a
/// sample apart ([`SPACING`]) on the quad's bilinear surface between its corners, with the field's cut squares
/// left out. The rim's samples take the field's own heights ([`land::Pit::ground`]), the lining's ground, so the
/// lining meets the stand-in's edge; a quad sharing them is cut too ([`meets_pit`]), so both sides of an edge
/// along the rim agree, and the surface is mixed exactly at its corners and edges, so two cut quads' copies of
/// a sample on their shared edge are the same bits. A side against a whole quad keeps no sample inside it: its
/// strip of squares is fanned to the side's two corners ([`fan_strip`]), so the whole quad's edge has no
/// T-junction on it.
fn cut_quad(geometry: &mut Geometry, corners: [u32; 4], corner: [f32; 2], step: f32) {
    let squares = (step / SPACING).round().max(1.0) as u32;
    let row = squares + 1;
    let first = geometry.positions.len() as u32;
    let [a, b, c, d] = corners.map(|index| index as usize);
    let mix = |values: [[f32; 3]; 4], u: f32, v: f32| {
        std::array::from_fn::<f32, 3, _>(|axis| {
            lerp(lerp(values[0][axis], values[1][axis], u), lerp(values[2][axis], values[3][axis], u), v)
        })
    };
    let positions = [a, b, c, d].map(|at| geometry.positions[at]);
    let normals = [a, b, c, d].map(|at| geometry.normals[at]);
    let uvs = [a, b, c, d].map(|at| geometry.uvs[at]);
    for j in 0..=squares {
        for i in 0..=squares {
            let (u, v) = (i as f32 / squares as f32, j as f32 / squares as f32);
            let mut position = mix(positions, u, v);
            let place = [corner[0] + i as f32 * SPACING, corner[1] + j as f32 * SPACING];
            if on_pit(place) {
                position[1] = land::Pit::ground(place);
            }
            geometry.positions.push(position);
            let normal = mix(normals, u, v);
            let length = normal.iter().map(|axis| axis * axis).sum::<f32>().sqrt().max(f32::EPSILON);
            geometry.normals.push(normal.map(|axis| axis / length));
            let [x, _, z] = mix(uvs.map(|[x, z]| [x, 0.0, z]), u, v);
            geometry.uvs.push([x, z]);
        }
    }
    // The sides against a whole quad, −X, +X, −Z and +Z, if they have samples inside them: never along the rim,
    // whose quads are all cut, and with no cut square in their strip, since the cut and its rim are whole metres.
    let whole = [[-step, 0.0], [step, 0.0], [0.0, -step], [0.0, step]]
        .map(|[x, z]| squares > 1 && !meets_pit([corner[0] + x, corner[1] + z], step));
    let [west, east, north, south] = whole.map(u32::from);
    let sample = |i: u32, j: u32| first + j * row + i;
    for j in north..squares - south {
        for i in west..squares - east {
            let place = [corner[0] + i as f32 * SPACING, corner[1] + j as f32 * SPACING];
            if land::PIT.cuts(place) {
                continue;
            }
            let at = sample(i, j);
            geometry.indices.extend([at, at + row, at + 1, at + 1, at + row, at + row + 1]);
        }
    }
    let last = squares;
    if whole[0] {
        let inner: Vec<u32> = (north..=last - south).map(|j| sample(1, j)).collect();
        fan_strip(geometry, [sample(0, 0), sample(0, last)], &inner);
    }
    if whole[1] {
        let inner: Vec<u32> = (north..=last - south).map(|j| sample(last - 1, j)).collect();
        fan_strip(geometry, [sample(last, 0), sample(last, last)], &inner);
    }
    if whole[2] {
        let inner: Vec<u32> = (west..=last - east).map(|i| sample(i, 1)).collect();
        fan_strip(geometry, [sample(0, 0), sample(last, 0)], &inner);
    }
    if whole[3] {
        let inner: Vec<u32> = (west..=last - east).map(|i| sample(i, last - 1)).collect();
        fan_strip(geometry, [sample(0, last), sample(last, last)], &inner);
    }
}

/// `a` to `b` by `t`, as `a * (1 - t) + b * t`: `a` at 0 and `b` at 1 to the bit, so a cut quad's corners and edges
/// are its neighbours' samples exactly (M6 W13c). `a + (b - a) * t` isn't: `lerp(3.0, 0.1, 1.0)` comes to
/// 0.099999905 that way.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a * (1.0 - t) + b * t
}

/// A strip of a cut quad's squares along a side against a whole quad (M6 W13c), drawn from the side's two
/// corners, `outer`, to the samples a square in, `inner`, in the same order, so the side has no sample inside
/// it: the first half fans from the first corner, the second from the second, and one triangle joins them.
/// Where the next side is fanned too, `inner` starts or ends a square in from it, and the two strips meet on
/// the corner square's diagonal.
fn fan_strip(geometry: &mut Geometry, outer: [u32; 2], inner: &[u32]) {
    let middle = (inner.len() - 1) / 2;
    for pair in 0..inner.len() - 1 {
        let hub = if pair < middle { outer[0] } else { outer[1] };
        push_triangle(geometry, [hub, inner[pair], inner[pair + 1]]);
    }
    push_triangle(geometry, [outer[0], outer[1], inner[middle]]);
}

/// A triangle of `geometry`'s, wound counter-clockwise seen from above as the cell mesh's squares are.
fn push_triangle(geometry: &mut Geometry, [a, b, c]: [u32; 3]) {
    let [p, q, r] = [a, b, c].map(|at| geometry.positions[at as usize]);
    let turn = (q[0] - p[0]) * (r[2] - p[2]) - (q[2] - p[2]) * (r[0] - p[0]);
    geometry.indices.extend(if turn < 0.0 { [a, b, c] } else { [a, c, b] });
}

/// The zone's probe grid: its box from the document over the walks' ground, seeing every terrain tile and tree
/// whose middle stands in it, under the zone's day. Grass is left out: a clump is too small to light the grid.
fn probe_grid(
    grid: &NatureGrid,
    spacing: PerCook<f32>,
    terrain: &[([f32; 2], AssetId)],
    trees: &[Instance],
) -> ProbeGridDocument {
    let inside = |x: f32, z: f32, margin: f32| {
        x >= grid.min[0] - margin
            && x <= grid.max[0] + margin
            && z >= grid.min[1] - margin
            && z <= grid.max[1] + margin
    };
    let tiles = terrain
        .iter()
        .filter(|(middle, _)| inside(middle[0], middle[1], simulation::CELL_SIZE))
        .map(|&(middle, mesh)| BakeMesh { mesh, translation: [middle[0], 0.0, middle[1]], yaw: 0.0 });
    let trees = trees.iter().filter(|tree| inside(tree.at[0], tree.at[2], 8.0)).map(|tree| BakeMesh {
        mesh: tree.mesh,
        translation: tree.at,
        yaw: tree.turn,
    });
    ProbeGridDocument {
        bounds: BakeBounds {
            min: [grid.min[0], grid.floor, grid.min[1]],
            max: [grid.max[0], grid.top, grid.max[1]],
        },
        spacing,
        visibility: grid.visibility,
        rays: grid.rays,
        surfel_rays: grid.surfel_rays,
        surfel_spacing: grid.surfel_spacing,
        bounces: grid.bounces,
        bounce_strength: grid.bounce_strength,
        timeline: BakeTimeline::Document(DAY.to_owned()),
        meshes: tiles.chain(trees).collect(),
    }
}

/// The terrain's grounds in its layer table's order (M6 W21): the zone's own and every area's, ordered by
/// [`LAYER_ORDER`], any it doesn't name after them in the areas' order.
fn terrain_stems(nature: &BenchNature) -> Vec<&str> {
    let mut stems: Vec<&str> = vec![nature.ground.as_str()];
    for stem in nature.areas.iter().map(|area| area.ground.as_str()).chain([PATH_GROUND]) {
        if !stems.contains(&stem) {
            stems.push(stem);
        }
    }
    // A stable sort: the grounds the order names by their place in it, the rest after, as they came.
    stems.sort_by_key(|stem| LAYER_ORDER.iter().position(|named| named == stem).unwrap_or(LAYER_ORDER.len()));
    stems
}

/// A stand-in built with its tile's unquantized heights, emitted after the terrain documents.
struct CellMesh {
    middle: [f32; 2],
    path: String,
    bytes: Vec<u8>,
}

/// The zone's terrain (M6 W13a): a tile a cell from the land's code ([`land::tile_with`]), its control map naming
/// each sample's ground as a layer, its tint the grounds' macro tint (M6 W21, [`macro_tint`]), its cover the zone's
/// grass ([`grass_cover`]), the layer table of the zone's grounds (in [`terrain_stems`]' order; a ground past the
/// fourth stands in as the zone's own on Mobile-Low) and the terrain document naming them.
/// Returns the document's ID, which the zone names, and the cell meshes in row order.
fn terrain_sources(
    nature: &BenchNature,
    tile_quads: u32,
    grounds: &BTreeMap<String, Ground>,
    sources: &mut Vec<Source>,
) -> Result<(AssetId, Vec<Vec<CellMesh>>), String> {
    let stems = terrain_stems(nature);
    // The legs of the walks whose treads wear a path (M6 W22b), each with its box grown by the path's reach: the
    // walks that keep a corridor, but the standpoints.
    let corridors = corridors(nature);
    let treads: Vec<Tread> = corridors
        .iter()
        .filter(|walk| {
            walk.points.windows(2).map(|leg| distance(leg[0], leg[1])).sum::<f32>() >= PATH_SHORTEST
        })
        .flat_map(|walk| walk.points.windows(2).map(|leg| Tread::new(leg[0], leg[1])))
        .collect();
    // What Mobile-Low draws past its layers: the zone's own ground, if it's among them, else the first.
    let stand_in = stems.iter().position(|stem| *stem == nature.ground).filter(|&at| at < MOBILE_LOW_LAYERS);
    let surface =
        |stem: &str| grounds.get(stem).ok_or_else(|| format!("no surface `surfaces/{stem}.ptex.ron`"));
    let mut layers = Vec::new();
    for (index, stem) in stems.iter().enumerate() {
        let ground = surface(stem)?;
        // Past Mobile-Low's layers, its stand-in drawn in its colour (line 47's review): its colour map's mean over
        // the stand-in's, so the forest floor drawn as the meadow stays olive while the desktops draw its own map.
        let low = (index >= MOBILE_LOW_LAYERS).then_some(stand_in.unwrap_or(0));
        let low_color = match low {
            Some(low) => {
                let under = surface(stems[low])?.mean;
                Some(std::array::from_fn(|c| {
                    (ground.mean[c] / under[c].max(1e-4)).clamp(1e-3, MAX_LOW_COLOR)
                }))
            }
            None => None,
        };
        layers.push(TerrainLayer {
            name: (*stem).to_owned(),
            albedo: ground.color,
            normal: ground.normal,
            tiling: if *stem == SLOPE_GROUND { ROCK_TILING } else { TERRAIN_TILING },
            low: low.map(|low| low as u8),
            low_color,
        });
    }
    // Its look (M6 W13b): the family's defaults, and the rock ground over its steep slopes, if a ground is rock, on
    // a wide ramp (M6 W21): the hills' flanks steepen into it, the cave's mound and the valley's walls take it.
    // Desaturated as the zone's other grounds are (M6 W20's `tree::DESATURATION`).
    let material = TerrainMaterial {
        slope: stems.iter().position(|stem| *stem == SLOPE_GROUND).map(|layer| TerrainSlope {
            layer: layer as u8,
            start: SLOPE_START,
            end: SLOPE_END,
        }),
        distance: DistanceStylization {
            desaturation: tree::DESATURATION,
            ..TerrainMaterial::default().distance
        },
        ..TerrainMaterial::default()
    };
    material.validate().map_err(|error| format!("its terrain's material: {error}"))?;
    let material_path = format!("{TERRAIN_DIR}/{PART}.ground.material.ron");
    sources.push(Source::asset(
        material_path.clone(),
        document_bytes(&material),
        ImportSettings::Material(MaterialSettings::default()),
    ));
    let table = TerrainLayersDocument { layers, material: Some(asset_id(PART, &material_path)) };
    table.check().map_err(|error| format!("its terrain's layers: {error}"))?;
    let layer =
        |stem: &str| stems.iter().position(|held| *held == stem).expect("every ground is a layer") as u8;
    let mut land = Land::DIRECT;
    // The tiles ascend [x, z], but mesh sources, instances and the probe bake ascend [z, x].
    let mut mesh_rows: Vec<_> = (land::CELLS.min[1]..=land::CELLS.max[1]).map(|_| Vec::new()).collect();
    let mut tiles = Vec::new();
    let mut nearby = Vec::new();
    for cell in land::CELLS.iter() {
        land.sample_column(cell.x, tile_quads);
        let mut tile = land::tile_with(cell, |at| land.height(at));
        let corner = [cell.x as f32 * nature.cell_size, cell.z as f32 * nature.cell_size];
        // Most cells have no path. Keep only treads whose expanded box touches the closed tile.
        nearby.clear();
        nearby.extend(treads.iter().filter(|tread| {
            (0..2).all(|axis| {
                tread.min[axis] <= corner[axis] + nature.cell_size && tread.max[axis] >= corner[axis]
            })
        }));
        for j in 0..tile.side {
            for i in 0..tile.side {
                let at = [corner[0] + i as f32 * SPACING, corner[1] + j as f32 * SPACING];
                let ground = nature.ground_at(at);
                let base = layer(ground);
                let edge = edge_blend(nature, at, ground);
                let worn = if PATH_ON.contains(&ground) { worn(at, &nearby) } else { 0.0 };
                let (overlay, blend) =
                    overlaid(edge, worn).map_or((0, 0), |(other, blend)| (layer(other), blend));
                // The land's holes stay (M6 W13c): they're the simulation's.
                let control = tile.control(i, j);
                let index = tile.index_of(i, j);
                tile.control[index] = Control { base, overlay, blend, ..control }.pack();
                // The tint across an edge as the layers are blended there, so it steps with neither.
                let crown = crown(&land, at);
                let tint = macro_tint(at, ground, crown);
                tile.tint[index] = edge.map_or(tint, |(other, blend)| {
                    let theirs = macro_tint(at, other, crown);
                    let share = f32::from(blend) / 255.0;
                    std::array::from_fn(|c| {
                        let mixed = f32::from(tint[c]) + (f32::from(theirs[c]) - f32::from(tint[c])) * share;
                        mixed.round() as u8
                    })
                });
                tile.cover[index] = grass_cover(nature, &corridors, &land, at);
            }
        }
        let path = format!("{TERRAIN_DIR}/{PART}.{}.{}{TILE_SUFFIX}", cell.x, cell.z);
        // Its cell mesh stands in for it: placed undrawn while the terrain draws.
        let place = [cell.x - land::CELLS.min[0], cell.z - land::CELLS.min[1]];
        let mesh_path = cell_mesh_path(place);
        let stand_in = Some(asset_id(PART, &mesh_path));
        tiles.push(TerrainTileEntry { cell: [cell.x, cell.z], tile: asset_id(PART, &path), stand_in });
        sources.push(Source::asset(path, tile.to_bytes(), ImportSettings::TerrainTile(Default::default())));
        let middle = corner.map(|v| v + nature.cell_size * 0.5);
        mesh_rows[place[1] as usize].push(CellMesh {
            middle,
            path: mesh_path,
            bytes: land.tile(middle, nature.cell_size, tile_quads),
        });
    }
    let layers_path = format!("{TERRAIN_DIR}/{PART}{LAYERS_SUFFIX}");
    let document = TerrainDocument {
        spacing: SPACING,
        heights: land::HEIGHTS,
        layers: asset_id(PART, &layers_path),
        cells: land::CELLS,
        tiles,
    };
    document.check().map_err(|error| format!("its terrain: {error}"))?;
    let path = format!("{TERRAIN_DIR}/{PART}{TERRAIN_SUFFIX}");
    let id = asset_id(PART, &path);
    sources.push(Source::asset(
        layers_path,
        document_bytes(&table),
        ImportSettings::TerrainLayers(Default::default()),
    ));
    sources.push(Source::asset(path, document_bytes(&document), ImportSettings::Terrain(Default::default())));
    Ok((id, mesh_rows))
}

/// The terrain's cover at `at`: how dense grass grows there and of which of the foliage document's layers (M6 W15a).
/// The forest's grows on its block whole, as its layer's outline says off the terrain; the open meadow's (M6 G11) by
/// [`meadow_cover`], easing into the fight's clearing, whose short grass is thinner ([`clearing_cover`]); none on any
/// other ground, on a walk or by the water. All of it thins to nothing as the ground steepens ([`grass_slope`]) and
/// toward a rock ([`grass_by_rocks`]). A function of the place alone, so neighbouring tiles agree on their shared edge.
fn grass_cover(nature: &BenchNature, corridors: &[&WalkRail], land: &Land, at: [f32; 2]) -> [u8; 2] {
    let (share, layer) = match nature.area_at(at) {
        Some(area) if area.forest => (1.0, forest::FOREST_LAYER),
        Some(_) => return [0, 0],
        None if !nature.dry_and_clear(at, corridors) => return [0, 0],
        None => {
            let out = out_of_clearing(at);
            let share = clearing_cover(at) * (1.0 - out) + meadow_cover(at) * out;
            // The rim's clumps are of one or the other, more of the meadow's the farther out, so its tall grass
            // comes in by tufts and not along a line.
            let tuft = 0.5 + 0.5 * land::value_noise(at[0] / 1.9, at[1] / 1.9, 0x636c);
            (share, if tuft < out { forest::MEADOW_LAYER } else { forest::CLEARING_LAYER })
        }
    };
    [(share * grass_slope(land, at) * grass_by_rocks(at) * 255.0).round() as u8, layer]
}

/// How much of its grass the ground at `at` keeps for the rocks (M6 W22b): none within half of [`ROCK_CLEAR`] of a
/// rock's footprint, where its stone flares into the ground, easing in over a metre past that, so the edge reads as
/// no ring. The runtime grass keeps off nothing but the walks and the water, so the cover keeps it out of a rock.
fn grass_by_rocks(at: [f32; 2]) -> f32 {
    let edge = 0.5 * ROCK_CLEAR;
    land::smoothstep(edge, edge + 1.0, from_rocks(at))
}

/// A leg of a walk whose tread wears a path (M6 W22b): its ends, and its box grown by [`PATH_TREAD`]'s reach and the
/// fray's, which a sample outside of is no nearer than that.
struct Tread {
    ends: [[f32; 2]; 2],
    min: [f32; 2],
    max: [f32; 2],
}

impl Tread {
    fn new(a: [f32; 2], b: [f32; 2]) -> Self {
        let reach = PATH_TREAD[1] + PATH_FRAY;
        Self {
            ends: [a, b],
            min: [a[0].min(b[0]) - reach, a[1].min(b[1]) - reach],
            max: [a[0].max(b[0]) + reach, a[1].max(b[1]) + reach],
        }
    }
}

/// The one overlay a texel of the control map takes (M6 W22b): an edge's other ground or the worn path, whichever
/// blends in more, so where a walk crosses an edge the path's rim fades into the edge's blend and not to bare base.
fn overlaid(edge: Option<(&str, u8)>, worn: f32) -> Option<(&str, u8)> {
    let path = (worn > 0.0).then(|| (PATH_GROUND, (worn * 255.0).round() as u8));
    match (edge, path) {
        (Some(edge), Some(path)) => Some(if path.1 > edge.1 { path } else { edge }),
        (edge, path) => edge.or(path),
    }
}

/// How far the path's edge frays in and out along it, in metres: a slow noise, so it reads as worn and not ruled.
const PATH_FRAY: f32 = 0.35;

/// How worn the ground at `at` is (M6 W22b), from 1 within [`PATH_TREAD`]'s first of the nearest tread's rail to 0 past
/// its second, the edge frayed by a noise of a metre or so ([`PATH_FRAY`]).
fn worn(at: [f32; 2], treads: &[&Tread]) -> f32 {
    let near = treads
        .iter()
        .filter(|tread| (0..2).all(|axis| (tread.min[axis]..=tread.max[axis]).contains(&at[axis])))
        .map(|tread| segment(at, tread.ends[0], tread.ends[1]).1)
        .fold(f32::MAX, f32::min);
    if near == f32::MAX {
        return 0.0;
    }
    let fray = PATH_FRAY * land::value_noise(at[0] / 1.3, at[1] / 1.3, 0x7061);
    1.0 - land::smoothstep(PATH_TREAD[0], PATH_TREAD[1], near + fray)
}

/// How dense the open meadow's grass grows at `at` (M6 G11), as a share: 0.6 to 0.9 in broad swells, and nothing in
/// bare patches some ten metres across, whose edges thin out over a metre or two.
fn meadow_cover(at: [f32; 2]) -> f32 {
    let noise = |scale: f32, salt: u32| land::value_noise(at[0] / scale, at[1] / scale, salt);
    let swell = 0.6 + 0.15 * (1.0 + noise(38.0, 0x6d63));
    let patch = 0.7 * noise(17.0, 0x6d64) + 0.3 * noise(6.0, 0x6d65);
    swell * land::smoothstep(-0.56, -0.42, patch)
}

/// How dense the short grass of the fight's clearing grows at `at` (M6 G11), as a share: 0.3 to 0.5, so the ground
/// and what a fight lays on it show between the clumps.
fn clearing_cover(at: [f32; 2]) -> f32 {
    0.4 + 0.1 * land::value_noise(at[0] / 9.0, at[1] / 9.0, 0x636d)
}

/// How far `at` is out of the fight's clearing (M6 G11): 0 over its inner ground, 1 in the meadow, easing between over
/// a rim some 14 metres wide about the edge of its flat square, which a slow noise bends so that it reads as no square.
fn out_of_clearing(at: [f32; 2]) -> f32 {
    let [x, z] = [0, 1].map(|axis| (at[axis] - simulation::CLEARING[axis]).abs());
    // A square with its corners rounded off.
    let corner = simulation::FLAT_HALF * 0.5;
    let past = [(x - corner).max(0.0), (z - corner).max(0.0)];
    let reach = corner + (past[0] * past[0] + past[1] * past[1]).sqrt();
    let bend = 5.0 * land::value_noise(at[0] / 13.0, at[1] / 13.0, 0x636e);
    land::smoothstep(simulation::FLAT_HALF - 12.0, simulation::FLAT_HALF + 2.0, reach + bend)
}

/// The cosines of the slopes the grass starts to thin at, 26 degrees, and is gone by, [`forest::GRASS_SLOPE`]'s 32: the
/// terrain's rock shows from about there (M6 W21).
const GRASS_THINS: f32 = 0.898_794;
const GRASS_ENDS: f32 = 0.848_048;

/// How much of its grass the ground at `at` keeps for its slope (M6 G11).
fn grass_slope(land: &Land, at: [f32; 2]) -> f32 {
    land::smoothstep(GRASS_ENDS, GRASS_THINS, land.normal(at, SPACING)[1])
}

/// Where the cell mesh of the cell `[column, row]` cells from the zone's north-west corner is written: the ground of
/// the same land the terrain draws, which the probe grid bakes against and which stands in for its cell's tile
/// (M6 W13a), the measure's baseline.
fn cell_mesh_path([column, row]: [i32; 2]) -> String {
    format!("terrain/tile_{column:02}_{row:02}.glb")
}

/// How far either side of an edge between two areas' grounds the control map blends them, in metres (M6 W13b).
const EDGE_BLEND: f32 = 6.0;

/// The ground across the nearest edge between areas' grounds within [`EDGE_BLEND`] of `at`, whose ground is
/// `ground`, and how much of it the sample takes as its overlay: half at the edge, easing to none at the reach, so
/// the samples either side agree and the material's noise and heights paint the edge (M6 W13b). Only the four
/// axis directions look, since every area is a box.
fn edge_blend<'a>(nature: &'a BenchNature, at: [f32; 2], ground: &str) -> Option<(&'a str, u8)> {
    // Near an area's edge: how far outside its box `at` stands (inside, negative) on the farthest axis.
    let near = land::AREAS.iter().any(|area| {
        let outside = [area.min[0] - at[0], at[0] - area.max[0], area.min[1] - at[1], at[1] - area.max[1]];
        outside.into_iter().fold(f32::MIN, f32::max).abs() <= EDGE_BLEND + SPACING
    });
    if !near {
        return None;
    }
    let steps = (EDGE_BLEND / SPACING).ceil() as u32;
    (1..=steps).find_map(|step| {
        let reach = step as f32 * SPACING;
        [[reach, 0.0], [-reach, 0.0], [0.0, reach], [0.0, -reach]].into_iter().find_map(|[dx, dz]| {
            let other = nature.ground_at([at[0] + dx, at[1] + dz]);
            (other != ground).then(|| {
                let share = 0.5 * (1.0 - (reach - SPACING) / EDGE_BLEND);
                (other, (share.clamp(0.0, 1.0) * 255.0).round() as u8)
            })
        })
    })
}

/// How the macro tint moves a ground (M6 W21): its value's middle and its swing either side, and its hue's swing,
/// as shares (sRGB, over the layers).
#[derive(Clone, Copy, Debug, PartialEq)]
struct TintRange {
    middle: f32,
    value: f32,
    hue: f32,
}

impl TintRange {
    /// A ground's range by its stem: sand's ±3% (a beach reads pale and even); snow's none in value (at its middle
    /// of 1 the hue's swing tilts it cool or warm, its brightest channel full, so it darkens by under 1% in luma);
    /// rock's ±13% and no hue (its faces carry their own); the forest floor's ±13%, light enough to read under its
    /// trees; the meadow's ±15%, which carries its broad lights and hollows over its fine texture.
    fn of(ground: &str) -> Self {
        match ground {
            "sand" => Self { middle: 0.97, value: 0.03, hue: 0.02 },
            "snow" => Self { middle: 1.0, value: 0.0, hue: 0.03 },
            "rock" => Self { middle: 0.87, value: 0.13, hue: 0.0 },
            "meadow" => Self { middle: 0.85, value: 0.15, hue: 0.1 },
            _ => Self { middle: 0.87, value: 0.13, hue: 0.08 },
        }
    }
}

/// How far either side of a sample the macro tint reads the land's curvature, in metres.
const CURVE_REACH: f32 = 6.0;
/// The curvature (the heights' Laplacian, per metre) that takes the macro tint's full swing: about the land's
/// roundest tenth, crowns and hollows (over the zone at a 10 m grid, M6 W21, its 5th and 95th percentiles were
/// -0.0035 and 0.0028, with the bowls, mounds and banks past them).
const CURVE_FULL: f32 = 0.003;

/// The land's curvature at `at`, -1 (a hollow, at [`CURVE_FULL`] or more) to 1 (a crown): the heights' Laplacian
/// [`CURVE_REACH`] either side, negated so that a crown is positive.
fn crown(land: &Land, at: [f32; 2]) -> f32 {
    let reach = CURVE_REACH;
    let middle = land.height(at);
    let around = land.height([at[0] + reach, at[1]])
        + land.height([at[0] - reach, at[1]])
        + land.height([at[0], at[1] + reach])
        + land.height([at[0], at[1] - reach]);
    let laplacian = (around - 4.0 * middle) / (reach * reach);
    (-laplacian / CURVE_FULL).clamp(-1.0, 1.0)
}

/// How far the macro tint's patches are stretched before they're held to -1 to 1: a sum of value noise rarely
/// leaves ±0.5, so unstretched it would draw under half of a ground's value swing.
const PATCH_GAIN: f32 = 2.2;

/// The terrain's macro tint at `at` on `ground` (M6 W13b, retuned in M6 W21), sRGB over the layers: patches at
/// three scales, 48 m, 12 m and 5 m, darker and lighter by up to the ground's value swing ([`TintRange`]), lighter
/// on the land's crowns and darker in its hollows, and warmer where it's lighter and cooler where it's darker, so a
/// wide stretch of one ground reads as land, not as one repeat. The finer two weigh the most, so a view that stands
/// whole in one broad patch keeps its own lights and darks. A function of the place and its ground alone, so
/// neighbouring tiles agree on their shared edge.
fn macro_tint(at: [f32; 2], ground: &str, crown: f32) -> [u8; 4] {
    let range = TintRange::of(ground);
    let broad = land::value_noise(at[0] / 48.0, at[1] / 48.0, 0x7e47);
    let near = land::value_noise(at[0] / 12.0, at[1] / 12.0, 0x7e48);
    let close = land::value_noise(at[0] / 5.0, at[1] / 5.0, 0x7e49);
    let patches = (PATCH_GAIN * (0.2 * broad + 0.45 * near + 0.35 * close)).clamp(-1.0, 1.0);
    let shade = range.middle + range.value * (0.75 * patches + 0.25 * crown);
    let warm = range.hue * (0.5 * crown + 0.5 * patches);
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [byte(shade * (1.0 + warm)), byte(shade), byte(shade * (1.0 - warm)), 255]
}

/// A surface of `surfaces/`: its material, and its colour and normal maps, which its terrain layer reads.
#[derive(Clone, Copy, Debug)]
struct Ground {
    material: AssetId,
    color: AssetId,
    normal: AssetId,
    /// Its colour map's mean, linear RGB ([`mean_color`]).
    mean: [f32; 3],
}

/// The texels a side a surface's colour map is drawn at to take its mean ([`mean_color`]): its pattern repeats
/// whatever the size, so a small drawing's mean is the cooked map's.
const MEAN_SIZE: u32 = 128;

/// `surface`'s colour map's mean, linear RGB, drawn at [`MEAN_SIZE`]: what a terrain layer's stand-in colour is
/// taken from (line 47's review, [`terrain_sources`]).
fn mean_color(surface: &ProceduralTexture) -> [f32; 3] {
    let map = ProceduralTexture { size: MEAN_SIZE, ..surface.clone() }.rasterize(SurfaceMap::Color);
    let mut sum = [0.0f64; 3];
    for pixel in &map.pixels {
        for (total, channel) in sum.iter_mut().zip(pixel) {
            *total += f64::from(*channel);
        }
    }
    sum.map(|total| (total / map.pixels.len().max(1) as f64) as f32)
}

/// Every surface in `dir` (`surfaces/`) as a material reading its three maps at `size` texels, by its stem.
fn grounds(dir: &Path, size: u32, sources: &mut Vec<Source>) -> Result<BTreeMap<String, Ground>, BenchError> {
    let mut materials = BTreeMap::new();
    let mut names: Vec<_> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    names.sort_by_key(|entry| entry.file_name());
    for entry in names {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(procedural::SOURCE_SUFFIX) else { continue };
        let path = entry.path();
        let surface = ProceduralTexture::read(&fs::read(&path)?)
            .map_err(|error| BenchError::Invalid { path: path.clone(), why: format!("{error:#}") })?;
        let surface = ProceduralTexture { size, ..surface };
        surface.check().map_err(|error| BenchError::Invalid {
            path: path.clone(),
            why: format!("at {size} texels: {error}"),
        })?;
        let text = document_bytes(&surface);
        let [color, normal, mask] = SurfaceMap::ALL.map(|map| {
            let path = format!("textures/{stem}.{}.ptex.ron", map_name(map));
            let id = asset_id(PART, &path);
            let max_size = MaxSize {
                mobile: NonZeroU32::new(super::district::MOBILE_SET_SIZE).filter(|cap| size > cap.get()),
                ..MaxSize::NONE
            };
            sources.push(Source::asset(
                path,
                text.clone(),
                ImportSettings::ProceduralTexture(ProceduralSettings { map, max_size }),
            ));
            id
        });
        let material = EnvironmentMaterial {
            base_color: [1.0; 4],
            base_color_map: Some(color),
            normal_map: Some(normal),
            mask_map: Some(mask),
            roughness: 1.0,
            roughness_range: [0.4, 1.0],
            specular_clamp: 0.25,
            wrap: 0.4,
            terminator: Terminator { width: 0.06, growth: 0.008, band: None },
            distance: DistanceStylization { start: 30.0, end: 400.0, desaturation: tree::DESATURATION },
            ..EnvironmentMaterial::default()
        };
        material
            .validate()
            .map_err(|error| BenchError::Invalid { path: path.clone(), why: format!("{error:#}") })?;
        let material_path = format!("materials/{stem}.material.ron");
        let ground =
            Ground { material: asset_id(PART, &material_path), color, normal, mean: mean_color(&surface) };
        materials.insert(stem.to_owned(), ground);
        sources.push(Source::asset(
            material_path,
            document_bytes(&material),
            ImportSettings::Material(MaterialSettings::default()),
        ));
    }
    Ok(materials)
}

fn map_name(map: SurfaceMap) -> &'static str {
    match map {
        SurfaceMap::Color => "color",
        SurfaceMap::Normal => "normal",
        SurfaceMap::Mask => "mask",
    }
}

/// The water bodies' materials (M6 H8a), the shipped presets' bytes under `water/`, so the zone's water is the
/// presets' and no body draws with the renderer's own look. The lake's and the sea's have a storm's waves (M6 H1a,
/// H1b), which the plan's sea share scales (the rain's 0.45 at dusk, so the walks see them): the lake's each 16 m or
/// longer, four squares of every tier's mesh, so none aliases, the drawn surface parting from the twin's between its
/// vertices by at most 4 cm at a storm on the desktops and 14 cm on the phones; the sea's longer, 24 to 48 m, each
/// held whole out to `cells / 16` of its wavelengths from the eye, and Mobile-Low's sea lies flat.
pub const WATER: [(&str, &[u8]); 4] = [
    (LAKE_MATERIAL, include_bytes!("../../../../content/water/lake.material.ron")),
    (RIVER_MATERIAL, include_bytes!("../../../../content/water/river.material.ron")),
    (POND_MATERIAL, include_bytes!("../../../../content/water/pond.material.ron")),
    (SEA_MATERIAL, include_bytes!("../../../../content/water/sea.material.ron")),
];
pub const LAKE_MATERIAL: &str = "water/lake.material.ron";
pub const RIVER_MATERIAL: &str = "water/river.material.ron";
pub const POND_MATERIAL: &str = "water/pond.material.ron";
pub const SEA_MATERIAL: &str = "water/sea.material.ron";

/// A named area's marker, a stone block 2 m a side and 3 m tall in one slot, which its cell merges.
const MARKER_PREFAB: &str = "prefabs/marker.assembly.ron";

/// The cave (M6 V3), standing at the cave area's middle in place of its marker.
const CAVE_PREFAB: &str = "prefabs/cave.assembly.ron";
/// The area the cave stands in.
const CAVE: &str = "cave";
/// The cover species the zone's outcrops are (M6 W22).
const OUTCROP: &str = "outcrop";
/// The area whose marker stands (M6 W22): the forest's, which G10's vines hang on.
const MARKED: &str = "forest";

/// The cave, rock boxes in the one `stone` slot about the mound's middle at its ground (+X east): a tunnel 4 m wide
/// and 4.5 m tall running east from its mouth at x = -12 to a chamber 16 m square and 7 m tall from x = 0, its
/// walls 2 m or more thick and sunk 4 m, so ground that rolls under them leaves no gap, and two rough blocks of
/// rock heaped over the roof. Axis-aligned, every size and place a whole or half metre.
fn cave_prefab() -> Vec<u8> {
    // (scale, at): each a `#box`, centred where it's placed.
    const ROCKS: [([f32; 3], [f32; 3]); 12] = [
        // The chamber: its back wall, its north and south walls, its front either side of the tunnel, the lintel
        // over the tunnel's end, and its roof.
        ([2.0, 12.0, 20.0], [17.0, 2.0, 0.0]),
        ([20.0, 12.0, 2.0], [8.0, 2.0, 9.0]),
        ([20.0, 12.0, 2.0], [8.0, 2.0, -9.0]),
        ([2.0, 12.0, 8.0], [-1.0, 2.0, 6.0]),
        ([2.0, 12.0, 8.0], [-1.0, 2.0, -6.0]),
        ([2.0, 3.5, 4.0], [-1.0, 6.25, 0.0]),
        ([20.0, 2.0, 20.0], [8.0, 8.0, 0.0]),
        // The tunnel: its walls, 6 m thick, and its roof.
        ([10.0, 9.0, 6.0], [-7.0, 0.5, 5.0]),
        ([10.0, 9.0, 6.0], [-7.0, 0.5, -5.0]),
        ([10.0, 2.0, 16.0], [-7.0, 5.5, 0.0]),
        // The rock heaped over both.
        ([24.0, 6.0, 24.0], [8.0, 12.0, 0.0]),
        ([12.0, 4.0, 14.0], [-7.0, 8.5, 0.0]),
    ];
    let place: Vec<String> = ROCKS
        .iter()
        .map(|([sx, sy, sz], [x, y, z])| {
            format!(
                "            (piece: \"#box\", scale: ({sx:?}, {sy:?}, {sz:?}), at: ({x:?}, {y:?}, {z:?}), slot: \
                 Some(\"stone\")),"
            )
        })
        .collect();
    format!(
        "// The nature zone's cave, generated by the benchmark's nature zone (`sapphire_pipeline::bench::nature`).
(
    type: \"sapphire::pipeline::Assembly\",
    version: 1,
    data: (
        kits: {{}},
        slots: [(name: \"stone\", tile: (12.0, 12.0))],
        surfaces: [],
        place: [
{}
        ],
    ),
)
",
        place.join("\n")
    )
    .into_bytes()
}

/// The ambiences the zone's volumes name (M6 V9), the shipped presets' bytes under `ambience/`: the lake's
/// fireflies and the cave's dust.
pub const AMBIENCES: [(&str, &[u8]); 3] = [
    (POLLEN, include_bytes!("../../../../content/ambience/pollen.ambience.ron")),
    (FIREFLIES, include_bytes!("../../../../content/ambience/fireflies.ambience.ron")),
    (CAVE_DUST, include_bytes!("../../../../content/ambience/cave_dust.ambience.ron")),
];
const POLLEN: &str = "ambience/pollen.ambience.ron";
const FIREFLIES: &str = "ambience/fireflies.ambience.ron";
/// The meadow the nature walk crosses north-west of the lake (south is +z), `(x, z)` from and to: pollen's by
/// day, about 290 m north of the clearing the zone starts by.
const MEADOW: ([f32; 2], [f32; 2]) = ([210.0, -250.0], [370.0, 30.0]);
const CAVE_DUST: &str = "ambience/cave_dust.ambience.ron";
/// How far past the lake's water its fireflies' volume reaches, in metres, before the preset's own reach.
const SHORE: f32 = 48.0;
/// The ambience volumes' look, which they lay at no strength: the shipped forest haze, since a volume's look keys
/// no grade (the zone's day does).
pub const VOLUME_LOOK: &str = "ambience/volume_look.ron";
const VOLUME_LOOK_BYTES: &[u8] = include_bytes!("../../../../content/looks/biomes/forest_haze_day.ron");

/// The zone's atmosphere volumes (M6 V9): each at no strength, so it tints nothing, naming an ambience. The
/// meadow's pollen over the [`MEADOW`] the walk crosses by day; the lake's
/// fireflies over its water and its shores, an ellipsoid reaching [`SHORE`] past the lake, so the nature walk, which
/// passes 40 m off its west shore, meets them; the cave area's dust over the whole area, its cave
/// (M6 V3) and all, a box as tall as its mound.
fn ambience_volumes() -> Vec<AtmosphereVolume> {
    let ([x, z], [across, along]) = simulation::LAKE;
    let cave = land::AREAS.iter().find(|area| area.name == "cave").expect("the land has a cave's area");
    let middle = cave.middle();
    let half = [(cave.max[0] - cave.min[0]) / 2.0, 12.0, (cave.max[1] - cave.min[1]) / 2.0];
    let volume = |name: &str, position: [f32; 3], shape: ZoneShape, ambience: &str| AtmosphereVolume {
        id: String::new(),
        name: name.to_owned(),
        position,
        shape,
        look: VOLUME_LOOK.to_owned(),
        blend: 0.0,
        strength: 0.0,
        priority: 0,
        ambience: Some(asset_id(PART, ambience)),
    };
    let ([west, south], [east, north]) = MEADOW;
    let meadow = [(west + east) / 2.0, (south + north) / 2.0];
    vec![
        volume(
            "meadow_pollen",
            [meadow[0], land::height(meadow), meadow[1]],
            ZoneShape::Box { half_extents: [(east - west) / 2.0, 12.0, (north - south) / 2.0], yaw: 0.0 },
            POLLEN,
        ),
        volume(
            "lake_fireflies",
            [x, simulation::WATER_HEIGHT, z],
            ZoneShape::Ellipsoid { radii: [across + SHORE, 12.0, along + SHORE], yaw: 0.0 },
            FIREFLIES,
        ),
        volume(
            "cave_dust",
            [middle[0], land::height(middle), middle[1]],
            ZoneShape::Box { half_extents: half, yaw: 0.0 },
            CAVE_DUST,
        ),
    ]
}

/// A walk lamp's head and arm (M6 V10b, V10c), about its light at the origin, its +X away from the walk: a glowing
/// core [`LAMP_HEAD`] a side in the `glow` slot, which [`LAMP_HEAD_MATERIAL`] fills, under a stepped iron roof, hung
/// by a short rod from an arm that reaches [`LAMP_POST_OUT`] along +X to the top of its post ([`LAMP_POST_PREFAB`]),
/// all but the core in the `iron` slot ([`LAMP_IRON_MATERIAL`]). The light, with no shadow, shines through it all.
const LAMP_PREFAB: &str = "prefabs/walk_lamp.assembly.ron";
/// A walk lamp's post (M6 V10c): an iron upright a metre tall from its foot, which each lamp's placement stretches
/// from under the ground at the post to its arm ([`LAMP_ARM_TOP`] over the light), so it stands on the land as
/// [`land::height`] has it there.
const LAMP_POST_PREFAB: &str = "prefabs/walk_lamp_post.assembly.ron";
/// A walk lamp's footing (M6 V10c): an iron block about the post's foot, turned to the ground's slope there.
const LAMP_FOOT_PREFAB: &str = "prefabs/walk_lamp_foot.assembly.ron";
const LAMP_HEAD_MATERIAL: &str = "materials/lamp_head.material.ron";
const LAMP_IRON_MATERIAL: &str = "materials/lamp_iron.material.ron";
/// How far over the light the lamp's arm's top stands, where the post ends, in metres.
const LAMP_ARM_TOP: f32 = 0.5 * LAMP_HEAD + 0.06 + 0.1 + 0.2 + 0.08;
/// How far under the ground at the post its foot stands, in metres, so the ground's samples between the land's
/// heights never show a gap under it.
const LAMP_POST_SINK: f32 = 0.15;
/// The footing's height, and how much of it stands under the ground at its middle, in metres.
const LAMP_FOOTING: [f32; 2] = [0.5, 0.2];

/// A piece of a generated assembly: a `#box` `scale` in size about `at`, in `slot`.
type Piece = ([f32; 3], [f32; 3], &'static str);

/// The lamp's head and arm, in the frame of [`LAMP_PREFAB`]'s docs: the core first.
fn lamp_pieces() -> [Piece; 5] {
    let half = 0.5 * LAMP_HEAD;
    let width = LAMP_POST_WIDTH;
    // The roof's eave and its top, the rod from the roof to the arm, and the arm from over the head to the post.
    let (eave, top, rod, arm) = (0.06, 0.1, 0.2, 0.08);
    let rod_foot = half + eave + top;
    let reach = LAMP_POST_OUT + 0.5 * width;
    [
        ([LAMP_HEAD; 3], [0.0; 3], "glow"),
        ([LAMP_HEAD + 0.24, eave, LAMP_HEAD + 0.24], [0.0, half + 0.5 * eave, 0.0], "iron"),
        ([LAMP_HEAD - 0.1, top, LAMP_HEAD - 0.1], [0.0, half + eave + 0.5 * top, 0.0], "iron"),
        ([0.05, rod, 0.05], [0.0, rod_foot + 0.5 * rod, 0.0], "iron"),
        ([reach, arm, arm], [0.5 * reach, LAMP_ARM_TOP - 0.5 * arm, 0.0], "iron"),
    ]
}

/// The post's piece: a metre tall from its foot at the origin.
fn lamp_post_pieces() -> [Piece; 1] {
    [([LAMP_POST_WIDTH, 1.0, LAMP_POST_WIDTH], [0.0, 0.5, 0.0], "iron")]
}

/// The footing's piece, about the ground at the origin.
fn lamp_foot_pieces() -> [Piece; 1] {
    let [height, under] = LAMP_FOOTING;
    let width = 2.0 * LAMP_FOOTING_HALF;
    [([width, height, width], [0.0, 0.5 * height - under, 0.0], "iron")]
}

/// An assembly of `pieces` in the slots its pieces name, as the generator writes one, with `what` its comment.
fn boxes_assembly(what: &str, pieces: &[Piece]) -> Vec<u8> {
    let mut slots: Vec<&str> = pieces.iter().map(|&(_, _, slot)| slot).collect();
    slots.sort_unstable();
    slots.dedup();
    let slots = slots
        .iter()
        .map(|slot| {
            let tile = if *slot == "glow" { LAMP_HEAD } else { 1.0 };
            format!("(name: \"{slot}\", tile: ({tile:?}, {tile:?}))")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let place = pieces
        .iter()
        .map(|([sx, sy, sz], [x, y, z], slot)| {
            format!("(piece: \"#box\", scale: ({sx:?}, {sy:?}, {sz:?}), at: ({x:?}, {y:?}, {z:?}), slot: Some(\"{slot}\"))")
        })
        .collect::<Vec<_>>()
        .join(",\n            ");
    format!(
        "// {what}, generated by the benchmark's nature zone (`sapphire_pipeline::bench::nature`).
(
    type: \"sapphire::pipeline::Assembly\",
    version: 1,
    data: (
        kits: {{}},
        slots: [{slots}],
        surfaces: [],
        place: [
            {place},
        ],
    ),
)
"
    )
    .into_bytes()
}

/// A walk lamp's placements (M6 V10c): its head and arm about its light, turned so its +X is the walk's left; its
/// post beyond it, from under the ground there to the arm; and the footing about the post's foot, turned to the
/// ground's slope. Each reads the land's height where it stands.
fn lamp_placements(
    lamp: &WalkLamp,
    land: &Land,
    placed: &dyn Fn(&str, [f32; 3]) -> Placement,
) -> [Placement; 3] {
    let [x, y, z] = lamp.light.position;
    let (sin, cos) = det::sin_cos(lamp.turn.to_radians());
    // The turn takes +X to (cos, −sin) in (x, z).
    let post = [x + cos * LAMP_POST_OUT, z - sin * LAMP_POST_OUT];
    let ground = land.height(post);
    let foot = ground - LAMP_POST_SINK;
    let head = Placement { turn: lamp.turn, ..placed(LAMP_PREFAB, lamp.light.position) };
    let upright = Placement {
        turn: lamp.turn,
        scale: [1.0, y + LAMP_ARM_TOP - foot, 1.0],
        ..placed(LAMP_POST_PREFAB, [post[0], foot, post[1]])
    };
    // The footing's up is the ground's normal under it (over its own half-width, so a step a metre off doesn't tip
    // it), or straight up where the ground under its corners lies within a few centimetres: in the lamp's turned
    // frame (the turn taken back off), a roll about Z then a pitch about X take +Y to it (`orientation`'s order, yaw
    // last).
    let [nx, ny, nz] = lamp_footing_up(land, post);
    let (along, across) = (nx * cos - nz * sin, nx * sin + nz * cos);
    let rotation = [det::atan2(across, ny).to_degrees(), lamp.turn, -det::asin(along).to_degrees()];
    let footing =
        Placement { rotation: Some(rotation), ..placed(LAMP_FOOT_PREFAB, [post[0], ground, post[1]]) };
    [head, upright, footing]
}

/// The footing's half-width, in metres.
const LAMP_FOOTING_HALF: f32 = 1.2 * LAMP_POST_WIDTH;

/// The up of a lamp's footing at `post`: straight up where the ground under its corners lies within 3 cm, else the
/// ground's normal over the footing's half-width.
fn lamp_footing_up(land: &Land, post: [f32; 2]) -> [f32; 3] {
    let h = LAMP_FOOTING_HALF;
    let corners =
        [[-h, -h], [h, -h], [-h, h], [h, h]].map(|[dx, dz]| land.height([post[0] + dx, post[1] + dz]));
    let (low, high) =
        corners.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(low, high), &y| (low.min(y), high.max(y)));
    if high - low < 0.03 { [0.0, 1.0, 0.0] } else { land.normal(post, h) }
}

/// The lamp head's material: a dark housing, a lantern's iron ([`LAMP_HEAD_BASE`]), whose glow is all time of day's
/// emission key's ([`LAMP_HEAD_EMISSION`], `emission_steady` 0): a dark head with a dim warm glow by day, lit at dusk
/// and night. The sun on a pale face read as a white square against the sky by day.
fn lamp_head_material() -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: LAMP_HEAD_BASE,
        roughness: 0.6,
        emission: LAMP_HEAD_EMISSION,
        ..EnvironmentMaterial::default()
    }
}

/// The lamp's post, footing, arm and roof (M6 V10c): the head's dark iron ([`LAMP_HEAD_BASE`]) with no glow, so the post
/// reads as a dark line against the dusk sky and the head as the one bright thing.
fn lamp_iron_material() -> EnvironmentMaterial {
    EnvironmentMaterial { base_color: LAMP_HEAD_BASE, roughness: 0.6, ..EnvironmentMaterial::default() }
}

fn marker_prefab() -> Vec<u8> {
    "// A named area's marker, generated by the benchmark's nature zone (`sapphire_pipeline::bench::nature`).
(
    type: \"sapphire::pipeline::Assembly\",
    version: 1,
    data: (
        kits: {},
        slots: [(name: \"stone\", tile: (2.0, 2.0))],
        surfaces: [],
        place: [(piece: \"#box\", scale: (2.0, 3.0, 2.0), at: (0.0, 1.5, 0.0), slot: Some(\"stone\"))],
    ),
)
"
    .as_bytes()
    .to_vec()
}

/// The pit's lining (M6 W13c): rock blocks under the terrain's cut ([`land::PIT`]), which its cell merges.
const PIT_PREFAB: &str = "prefabs/pit.assembly.ron";

/// How thick the pit's lining is, in metres: the colliders' walls' (`sapphire_synthetic_zone::nature`'s).
const PIT_LINING: f32 = 0.5;

/// How far a lining block stands over the higher of the ground at its ends, in metres: a lip of rock at the rim,
/// so the cut's edge never shows a gap down the side of the pit.
const PIT_LIP: f32 = 0.15;

/// The pit's lining as an assembly about the pit's middle, its heights the world's: its floor, a block under the
/// cut at the floor's height, and along each edge of the cut a block a metre, outside the cut, from under the floor
/// to a lip over the ground at the block's higher end, each drawing the rock ground in one slot. The cut's edge in
/// the terrain is the squares' edge, so each block's inner face is the pit's wall.
fn pit_prefab() -> Vec<u8> {
    let pit = land::PIT;
    let ([x0, z0], [x1, z1], floor) = (pit.min, pit.max, pit.floor());
    let [mx, mz] = pit.middle();
    let mut blocks = vec![([x0, floor - PIT_LINING, z0], [x1, floor, z1])];
    let bottom = floor - PIT_LINING;
    let top = |a: [f32; 2], b: [f32; 2]| land::Pit::ground(a).max(land::Pit::ground(b)) + PIT_LIP;
    for x in (x0 as i32)..(x1 as i32) {
        let (x, next) = (x as f32, x as f32 + 1.0);
        blocks.push(([x, bottom, z0 - PIT_LINING], [next, top([x, z0], [next, z0]), z0]));
        blocks.push(([x, bottom, z1], [next, top([x, z1], [next, z1]), z1 + PIT_LINING]));
    }
    for z in (z0 as i32)..(z1 as i32) {
        let (z, next) = (z as f32, z as f32 + 1.0);
        blocks.push(([x0 - PIT_LINING, bottom, z], [x0, top([x0, z], [x0, next]), next]));
        blocks.push(([x1, bottom, z], [x1 + PIT_LINING, top([x1, z], [x1, next]), next]));
    }
    let place: Vec<String> = blocks
        .iter()
        .map(|(min, max)| {
            let scale = [0, 1, 2].map(|axis| max[axis] - min[axis]);
            let at = [(min[0] + max[0]) * 0.5 - mx, (min[1] + max[1]) * 0.5, (min[2] + max[2]) * 0.5 - mz];
            format!(
                "            (piece: \"#box\", scale: ({:?}, {:?}, {:?}), at: ({:?}, {:?}, {:?}), slot: Some(\"stone\")),\n",
                scale[0], scale[1], scale[2], at[0], at[1], at[2]
            )
        })
        .collect();
    format!(
        "// The nature zone's pit's lining, generated by the benchmark's nature zone (`sapphire_pipeline::bench::nature`).
(
    type: \"sapphire::pipeline::Assembly\",
    version: 1,
    data: (
        kits: {{}},
        slots: [(name: \"stone\", tile: (12.0, 12.0))],
        surfaces: [],
        place: [
{}        ],
    ),
)
",
        place.concat()
    )
    .into_bytes()
}

/// A GLB of one mesh, a primitive a slot.
fn glb(name: &str, parts: &[(&str, &Geometry)]) -> Vec<u8> {
    let mut gltf = GltfWriter::default();
    let materials: Vec<usize> = parts
        .iter()
        .map(|(slot, _)| {
            gltf.add_material(json!({
                "name": slot,
                "pbrMetallicRoughness": { "baseColorFactor": [1.0, 1.0, 1.0, 1.0] },
            }))
        })
        .collect();
    let primitives: Vec<(&Geometry, Option<usize>)> =
        parts.iter().zip(&materials).map(|((_, geometry), material)| (*geometry, Some(*material))).collect();
    let mesh = gltf.add_mesh(name, &primitives);
    let root = gltf.add_node(json!({ "name": name, "mesh": mesh }));
    gltf.add_root(root);
    gltf.to_glb()
}

/// Points on a jittered grid of `spacing` over the rectangle, each kept where `keep` says, with a roll of its own.
fn scatter(
    min: [f32; 2],
    max: [f32; 2],
    spacing: f32,
    salt: u32,
    keep: &dyn Fn([f32; 2]) -> bool,
) -> Vec<([f32; 2], u32)> {
    let (columns, rows) =
        (((max[0] - min[0]) / spacing).floor() as u32, ((max[1] - min[1]) / spacing).floor() as u32);
    let mut points = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let roll = seed(&[salt, column, row]);
            let jitter = |salt: u32| (unit(noise::hash(roll ^ salt)) - 0.5) * 0.7;
            let at = [
                min[0] + (column as f32 + 0.5 + jitter(1)) * spacing,
                min[1] + (row as f32 + 0.5 + jitter(2)) * spacing,
            ];
            if keep(at) {
                points.push((at, roll));
            }
        }
    }
    points
}

/// How far `at` is from the polyline through `points`.
fn from_polyline(at: [f32; 2], points: &[[f32; 2]]) -> f32 {
    points.windows(2).map(|leg| segment(at, leg[0], leg[1]).1).fold(f32::MAX, f32::min)
}

/// How far `at` is outside the nearest rock's footprint (M6 W22b, [`simulation::ROCKS`]), in metres, negative inside
/// one: a rock's footprint is the circle of half its width about its middle, which its stone stands in.
fn from_rocks(at: [f32; 2]) -> f32 {
    simulation::ROCKS.iter().map(|rock| distance(at, rock.at) - rock.width / 2.0).fold(f32::MAX, f32::min)
}

mod cues;
pub mod floaters;
pub mod forest;
pub mod ring;

#[cfg(test)]
mod tests;
