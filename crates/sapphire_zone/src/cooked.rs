//! The cooked zone (`.szone`): an rkyv archive the runtime reads in place.
//!
//! Two halves, because they live by different rules. [`ZoneSimulation`] loads before the first step and
//! stays, and a replay pins a digest of it ([`ArchivedZone::simulation_digest`]). [`ZonePresentation`]
//! gates what's drawn: the backdrop and the cells, whose meshes, instances and lights the world
//! activates by distance.
//!
//! A changed layout takes a version bump and recooks from its document, as every cooked format's does. Versions 8
//! to the last but one are still read ([`Zone::upgrade`]), so a pack cooked before a bump loads: a version that
//! changes keeps its frozen layout there. The simulation's half has a version of its own ([`ZoneSimulation`]'s),
//! which the digest names, so a change to the presentation's alone moves no replay.
//!
//! [`Zone::read`] takes bytes that came from a pack, which needn't have come from our cooker: bytecheck
//! rules out a bad archive, and [`ArchivedZone::validate`] everything the runtime would otherwise have
//! to trust, each entry's values, every order an ID or a search leans on, and that the places' ranges
//! share out the instances and lights exactly.

use bevy_reflect::TypePath;
use sapphire_core::Name;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::AlignedVec;
use xxhash_rust::xxh3::Xxh3;

use crate::ambience::CookedZoneAmbience;
use crate::anchors::CookedAnchor;
use crate::atmosphere::CookedAtmosphere;
use crate::beams::CookedBeam;
use crate::document::{
    MAX_ENTRIES, MIN_EXTENT, ZoneError, check_color, check_finite, check_name, check_points, check_position,
    check_positive, check_scale, check_spot,
};
use crate::effects::CookedEffect;
use crate::floaters::CookedFloater;
use crate::fog_volumes::CookedFogVolume;
use crate::grid::{Bounds, CellCoord, Grid, MAX_COORDINATE};
use crate::look::{ZoneFog, ZoneFroxels, ZoneWeather, ZoneWind};
use crate::props::{ArchivedPropShape, CookedProp, CookedPropLook};
use crate::reflections::MAX_PROBES;
use crate::rooms::CookedRoom;
use crate::shelter::CookedZoneShelter;
use crate::sounds::CookedZoneSounds;
use crate::surfaces::CookedSurfaces;
use crate::terrain::{
    ArchivedCookedTerrainField, ArchivedCookedZoneTerrain, CookedTerrainField, CookedZoneTerrain,
};
use crate::water::{
    ArchivedCookedWaterVolume, ArchivedWaterShape, CookedWaterSurface, CookedWaterVolume, MAX_BODIES,
    WaterShape, WaterSurface, check_shore_margin,
};
use crate::weather::CookedWeatherPlan;
use crate::wind_volumes::CookedWindVolume;

mod v10;
mod v11;
mod v12;
mod v13;
mod v14;
mod v15;
mod v16;
mod v17;
mod v18;
mod v19;
mod v20;
mod v21;
mod v22;
mod v23;
mod v24;
mod v25;
mod v26;
mod v27;
mod v28;
mod v29;
mod v30;
mod v31;
mod v32;
mod v33;
mod v8;
mod v9;

/// Conventional file extension for cooked zones.
pub const ZONE_EXTENSION: &str = "szone";

/// A cooked zone. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::zone"]
pub struct Zone {
    pub simulation: ZoneSimulation,
    pub presentation: ZonePresentation,
}

impl Versioned for Zone {
    /// 1: M3 W1. 2: one navmesh in place of a list of tiles (P1). 3: exits (W4). 4: checkpoints (B4). 5:
    /// patrols, and who walks them (P3). 6: a sky material, wind, weather and fog in the presentation (M5 M6).
    /// 7: its reflection probes' asset (M5 L2). 8: a spot light's shadow flag (M5 L16). 9: water, in both
    /// halves (M6 W2). 10: rooms, in the presentation's (M6 U5). 11: a weather plan, in the presentation's
    /// (M6 W8a). 12: foliage's scatter sets, in the presentation's (M6 G1a). 13: atmosphere volumes, in the
    /// presentation's (M6 V1). 14: each water surface's drawn mesh, in the presentation's (M6 W3a). 15: each
    /// river's stretches, falls and effect sites, in the presentation's (M6 H3a). 16: terrain, its field in the
    /// simulation's and its tiles in the presentation's (M6 W12a). 17: wind volumes, in the presentation's
    /// (M6 Y1b). 18: surfaces, in the presentation's (M6 A6). 19: grapple anchors, in the simulation's (M6 A18).
    /// 20: sounds, in the presentation's (M6 U7). 21: placed effects, in the presentation's (M6 N9). 22: each cell's
    /// proxy, in the presentation's (M6 J7b). 23: shelter tiles, in the presentation's (M6 W6). 24: fog volumes,
    /// in the presentation's (M6 V2). 25: each terrain layer's kind of ground, in the presentation's surfaces
    /// (M6 W13b). 26: a fog volume's darkness and a light's flicker, in the presentation's (M6 V3). 27: lights'
    /// beams, in the presentation's (M6 V10). 28: ambience, in the presentation's (M6 V9). 29: a weather plan's
    /// story flags' overrides, in the presentation's (M6 Y6). 30: floaters, in the presentation's (M6 H5). 31:
    /// whether its air is lit in froxels, in the presentation's (M6 V14a). 32: which instances are far dressing, in
    /// the presentation's (M6 W22b). 33: its far trees, in the presentation's (M6 W16c). 34: props, in both
    /// halves (M7 D3b). Versions 8 to 33 are still read ([`Zone::upgrade`]).
    const VERSION: u32 = 34;
}

impl Versioned for ZoneSimulation {
    /// [`Zone::VERSION`] as of the last change to this half, which the digest names: a change to the
    /// presentation's alone bumps that and not this, so no replay's digest moves with it. 5: M3 P3. Water
    /// (M6 W2) left it there: the digest writes a water section only for a zone with water, so every zone
    /// without keeps its digest. So did terrain (M6 W12a), whose section is written only for a zone with terrain,
    /// and grapple anchors (M6 A18), whose section is written only for a zone with anchors. And props (M7 D3b).
    const VERSION: u32 = 5;
}

/// What the simulation reads of a zone. Everything here, and everything it references, is in a
/// replay's digest.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct ZoneSimulation {
    /// The zone's static colliders.
    pub colliders: Option<AssetId>,
    /// By ascending ID.
    pub spawners: Vec<CookedSpawner>,
    /// What spawners walk, by ascending ID: the points of the splines they name. A presentation's splines
    /// aren't in the digest, and these are.
    pub patrols: Vec<CookedPatrol>,
    /// By ascending ID.
    pub triggers: Vec<CookedTrigger>,
    /// By ascending ID.
    pub checkpoints: Vec<CookedCheckpoint>,
    /// The zone's navmesh, one flat graph however many tiles it baked from.
    pub navigation: Option<AssetId>,
    /// Encounters, ascending.
    pub encounters: Vec<AssetId>,
    /// By ascending ID.
    pub exits: Vec<CookedExit>,
    /// Its water's volumes, by ascending ID, which [`WaterVolumes`](crate::water::WaterVolumes) asks.
    pub water: Vec<CookedWaterVolume>,
    /// Its terrain's heights and holes (M6 W12a), whole on every cook: the [`terrain`](crate::terrain) module.
    pub terrain: Option<CookedTerrainField>,
    /// Its grapple anchors (M6 A18), by ascending ID: the [`anchors`](crate::anchors) module.
    pub anchors: Vec<CookedAnchor>,
    /// Its props (M7 D3b), by ascending ID: the [`props`](crate::props) module.
    pub props: Vec<CookedProp>,
}

/// A way out of a zone ([`Exit`](crate::Exit)). Only the IDs and the pack's name say where it goes: nothing of
/// the zone it names is a reference, so nothing of it loads or goes in this zone's pack.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedExit {
    /// The name's hash ([`Name`]), which a replay and a save name it by.
    pub id: u64,
    pub name: String,
    /// The zone it leads to.
    pub to: AssetId,
    /// That zone's pack, for mounting before anything of it can be read.
    pub pack: String,
    /// The spawner it arrives at, in that zone: the hash of its name.
    pub arrive: u64,
    /// Whether that zone's pack comes in ahead of time. How soon loading starts is no business of a replay's,
    /// so it stays out of the digest.
    pub prefetch: bool,
}

/// A place something spawns at.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSpawner {
    /// The name's hash ([`Name`]), which a replay and a save name it by.
    pub id: u64,
    pub name: String,
    /// Where its feet stand, in metres.
    pub position: [f32; 3],
    /// About +Y, in degrees; 0 faces +Z.
    pub yaw_degrees: f32,
    /// What spawns here, by a name gameplay knows.
    pub spawns: String,
    /// The ID of what it walks, in [`ZoneSimulation::patrols`].
    pub patrol: Option<u64>,
}

/// Where a spawner's walker walks: the points of a spline it names, in order.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedPatrol {
    /// The name's hash ([`Name`]), as its spline's is.
    pub id: u64,
    pub name: String,
    /// Each on the zone's navmesh, and with a way to it from the one before: a cook checked.
    pub points: Vec<[f32; 3]>,
    /// Whether it goes on from its last point to its first, rather than turning back.
    pub closed: bool,
}

/// A volume that raises an event when something enters it.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedTrigger {
    /// The name's hash ([`Name`]), which a replay and a save name it by.
    pub id: u64,
    pub name: String,
    /// The volume's center, in metres.
    pub position: [f32; 3],
    pub volume: CookedVolume,
    /// What it raises, by a name gameplay knows.
    pub event: String,
}

/// Somewhere a walk through the zone can start again: see the document's `Checkpoint`.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedCheckpoint {
    /// The name's hash ([`Name`]). A save holds the name, which outlives any one cook's order.
    pub id: u64,
    pub name: String,
    /// Where a player's feet stand when the zone starts here, in metres.
    pub position: [f32; 3],
    /// About +Y, in degrees; 0 faces +Z.
    pub yaw_degrees: f32,
    /// What reaches it, about its position.
    pub volume: CookedVolume,
}

/// A trigger's or a checkpoint's volume, about its position.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum CookedVolume {
    /// Along the zone's axes.
    Box {
        half_extents: [f32; 3],
    },
    Sphere {
        radius: f32,
    },
}

impl CookedVolume {
    /// Whether its extents are ones a test can use, or what's wrong with them.
    pub(crate) fn check(self) -> Result<(), String> {
        let good = |extent: f32| extent.is_finite() && (MIN_EXTENT..=MAX_COORDINATE).contains(&extent);
        match self {
            Self::Box { half_extents } if half_extents.iter().all(|&extent| good(extent)) => Ok(()),
            Self::Box { half_extents } => {
                Err(format!("half extents {half_extents:?} aren't from {MIN_EXTENT} to {MAX_COORDINATE} m"))
            }
            Self::Sphere { radius } if good(radius) => Ok(()),
            Self::Sphere { radius } => {
                Err(format!("radius {radius} isn't from {MIN_EXTENT} to {MAX_COORDINATE} m"))
            }
        }
    }
}

/// What only presentation reads of a zone.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct ZonePresentation {
    /// A cell's side, in metres ([`Grid`]).
    pub cell_size: f32,
    /// What stays for as long as the zone does.
    pub backdrop: Option<PlaceContents>,
    /// Cells that hold anything, by ascending `[x, z]`.
    pub cells: Vec<ZoneCell>,
    /// Every place's, the backdrop's first, then the cells' in order.
    pub instances: Vec<CookedInstance>,
    /// Likewise.
    pub lights: Vec<CookedLight>,
    /// The zone's ambient probe grid.
    pub probes: Option<AssetId>,
    /// Its reflection probes, baked by the cook beside its cells (`sapphire_assets::reflections`, M5 L2).
    pub reflections: Option<AssetId>,
    /// The time-of-day timeline's document, as RON text, its cook having checked it.
    pub day: Option<String>,
    /// The character light rig library's document, as RON text.
    pub rigs: Option<String>,
    /// Camera rails, by ascending ID.
    pub splines: Vec<CookedSpline>,
    /// The sky material its sky draws with, in place of the app's.
    pub sky: Option<AssetId>,
    /// The wind its plants sway in.
    pub wind: Option<ZoneWind>,
    /// How wet it is.
    pub weather: Option<ZoneWeather>,
    /// Its fog over its day's.
    pub fog: Option<ZoneFog>,
    /// Its air lit in froxels, if it is (M6 V14a, [`ZoneDocument::froxels`](crate::ZoneDocument::froxels)).
    pub froxels: Option<ZoneFroxels>,
    /// Its water's surfaces, one for each of [`ZoneSimulation::water`], in its order.
    pub water: Vec<CookedWaterSurface>,
    /// Where its sound takes a reverb (M6 U5), by ascending ID: the [`rooms`](crate::rooms) module.
    pub rooms: Vec<CookedRoom>,
    /// Which weather states its sky shows (M6 W8a): the [`weather`](crate::weather) module.
    pub weather_plan: Option<CookedWeatherPlan>,
    /// What grows on it (M6 G1a): its foliage's kinds and a scatter set for each cell its layers reach, the
    /// [`foliage`](crate::foliage) module.
    pub foliage: Option<CookedZoneFoliage>,
    /// Its far trees (M6 W16c): every cell's trees of its foliage's kinds with an impostor atlas, in one scatter set
    /// a renderer draws where it holds no cell's own ([`ScatterSet::far_trees`](crate::foliage::ScatterSet::far_trees)).
    /// `None` for a zone without foliage or whose foliage has no such kind.
    pub far_trees: Option<AssetId>,
    /// Its atmosphere volumes and the looks they name (M6 V1): the [`atmosphere`](crate::atmosphere) module.
    pub atmosphere: CookedAtmosphere,
    /// Its terrain's layer table and a tile a cell at the cook's spacing (M6 W12a), one for each of
    /// [`ZoneSimulation::terrain`]'s cells: the [`terrain`](crate::terrain) module.
    pub terrain: Option<CookedZoneTerrain>,
    /// Its wind volumes (M6 Y1b), by ascending ID: the [`wind_volumes`](crate::wind_volumes) module.
    pub wind_volumes: Vec<CookedWindVolume>,
    /// What its ground is made of, for footsteps and their prints (M6 A6): the [`surfaces`](crate::surfaces) module.
    pub surfaces: Option<CookedSurfaces>,
    /// Its ambience (M6 U7), each list by ascending ID: the [`sounds`](crate::sounds) module.
    pub sounds: CookedZoneSounds,
    /// Its placed effects (M6 N9), in order of their places, the backdrop's first, then each in the document's
    /// order: the [`effects`](crate::effects) module.
    pub effects: Vec<CookedEffect>,
    /// Each cell's proxy (M6 J7b), by the cell's index in [`Self::cells`]: one coarse mesh of the whole cell, its
    /// merged mesh and its instances, in the zone's space, which a renderer draws in their place past its far
    /// line. Empty for a zone whose sidecar asks for none; a cell with nothing to merge has `None`.
    pub proxies: Vec<Option<AssetId>>,
    /// Where rain and snow stop (M6 W6), a tile a cell, if its weather may let them fall: the
    /// [`shelter`](crate::shelter) module.
    pub shelter: Option<CookedZoneShelter>,
    /// Its fog volumes (M6 V2), by ascending ID: the [`fog_volumes`](crate::fog_volumes) module.
    pub fog_volumes: Vec<CookedFogVolume>,
    /// Its lights' beams (M6 V10), by ascending light, at most one a light: the [`beams`](crate::beams) module.
    pub beams: Vec<CookedBeam>,
    /// Its ambient life (M6 V9): the ambiences it and its volumes name, their terms held: the
    /// [`ambience`](crate::ambience) module.
    pub ambience: CookedZoneAmbience,
    /// Which of [`Self::instances`] ride the water (M6 H5), by ascending instance: the [`floaters`](crate::floaters)
    /// module.
    pub floaters: Vec<CookedFloater>,
    /// Which of [`Self::instances`] are far dressing (M6 W22b, [`Instance::far`](crate::Instance::far)), by
    /// ascending instance, each the backdrop's: a far rock or a landmark a tier that leaves far dressing out doesn't
    /// place (Mobile-Low's).
    pub far: Vec<u32>,
    /// Its props' meshes and sounds (M7 D3b), one for each of [`ZoneSimulation::props`], in its order: the
    /// [`props`](crate::props) module.
    pub props: Vec<CookedPropLook>,
}

/// A zone's foliage, cooked: the assets a renderer draws its plants from.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedZoneFoliage {
    /// The foliage document's kinds (`.sfoliage`), by its sidecar's ID.
    pub foliage: AssetId,
    /// A set for each cell its layers reach, some perhaps empty, by ascending `[x, z]`.
    pub cells: Vec<CookedScatterCell>,
}

/// A cell's scatter set, a sub-asset of the zone (`town.scatter.2.-1.sscatter`).
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedScatterCell {
    /// `[x, z]`.
    pub coord: [i32; 2],
    pub scatter: AssetId,
}

/// One cell of a zone's grid.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct ZoneCell {
    /// `[x, z]`.
    pub coord: [i32; 2],
    pub contents: PlaceContents,
}

/// What the backdrop or a cell holds.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct PlaceContents {
    /// The placed prefabs' geometry, merged and in the zone's space, so it draws with no transform. A
    /// place with only instances or lights has none.
    pub mesh: Option<AssetId>,
    /// Around the mesh, the instances and the lights' reach, in metres, in the zone's space: this may
    /// lie up to one cell past a cell's square ([`Grid::overreach`]).
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    /// Its range in [`ZonePresentation::instances`].
    pub first_instance: u32,
    pub instance_count: u32,
    /// Its range in [`ZonePresentation::lights`].
    pub first_light: u32,
    pub light_count: u32,
}

/// One mesh asset drawn on its own.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedInstance {
    pub mesh: AssetId,
    pub position: [f32; 3],
    /// A unit quaternion: x, y, z, w.
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// A local light, as the renderer's `LocalLight` takes one.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedLight {
    pub position: [f32; 3],
    /// Linear RGB.
    pub color: [f32; 3],
    pub intensity: f32,
    /// Distance in metres at which it has faded to nothing.
    pub range: f32,
    pub shape: CookedLightShape,
    /// Its intensity follows time of day's night, as a lamp's does.
    pub at_night: bool,
    /// How it flickers (M6 V3, [`LightFlicker`](crate::LightFlicker)), or `None` for steady.
    pub flicker: Option<CookedFlicker>,
}

/// A [`CookedLight`]'s flicker: [`LightFlicker`](crate::LightFlicker)'s values and its phase.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedFlicker {
    pub amplitude: f32,
    /// Changes a second.
    pub rate: f32,
    /// Its phase: the low bits of the hash of the light's ID ([`Name`]).
    pub seed: u32,
}

/// The shape of a [`CookedLight`]'s light.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum CookedLightShape {
    Point,
    /// A cone along `direction`, which needn't be unit length. Half angles, in radians. `shadow`: its
    /// author asks it to cast shadows (M5 L16).
    Spot {
        direction: [f32; 3],
        inner_angle: f32,
        outer_angle: f32,
        shadow: bool,
    },
}

/// A curve through points, for a camera to ride.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedSpline {
    /// The name's hash ([`Name`]).
    pub id: u64,
    pub name: String,
    /// A Catmull-Rom's control points.
    pub points: Vec<[f32; 3]>,
    pub closed: bool,
}

impl Zone {
    pub fn to_cooked(&self) -> Result<AlignedVec, ZoneError> {
        Ok(sapphire_serialize::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, checking the envelope, the archive and every value the runtime
    /// reads ([`ArchivedZone::validate`]).
    pub fn read(bytes: &[u8]) -> Result<&ArchivedZone, ZoneError> {
        let zone = sapphire_serialize::access::<Self>(bytes)?;
        zone.validate()?;
        Ok(zone)
    }

    /// Cooked zone bytes of an older version as this version's, checked by [`Self::read`]; `None` for bytes
    /// already at this version, which are left for the reader to check. Version 8 reads as a zone with no water,
    /// no rooms and no weather plan, version 9 as one with no rooms and no plan, version 10 as one with no plan,
    /// version 11 as one with no foliage, version 12 as one with no atmosphere volumes, version 13 as one with
    /// no drawn water, version 14 as one with no river readings, version 15 as one with no terrain, version 16 as
    /// one with no wind volumes, version 17 as one with no surfaces, version 18 as one with no anchors, version 19
    /// as one with no sounds, version 20 as one with no placed effects, version 21 as one with no cell proxies,
    /// version 22 as one with no shelter tiles, version 23 as one with no fog volumes, version 24 as one whose
    /// surfaces name no terrain layer's kind, version 25 as one whose fog volumes have no darkness and whose
    /// lights don't flicker, version 26 as one with no beams, version 27 as one with no ambience, version 28 as
    /// one whose weather plan has no story flags' overrides, version 29 as one with no floaters, version 30 as
    /// one whose air isn't lit in froxels, version 31 as one with no far dressing and no far trees, version 32 as
    /// one with no far trees and version 33 as one with no props, each with the digest it had (cooker rule 2, for one
    /// release). An old zone has no props, none before 33 has far trees, none before 32 far dressing, none before 31
    /// air lit in froxels, none before 30 floaters, none before 29 a plan with overrides, none before 28 names
    /// ambience, none before 27 has beams, none before 26 darkness or flicker, none before 25 surfaces that name a
    /// layer's kind, none before 24 fog volumes, none before 23 shelter (rain and snow fall through it as through open
    /// sky), none before 22 proxies, none before 21 placed effects, none before 20 sounds, none before 19 anchors, none
    /// before 18 surfaces, none before 17 wind volumes, none before 16 terrain, none before 15 a river's reading, none
    /// before 14 a water surface's mesh, and none before 13 atmosphere volumes. Any other version is
    /// [`CookedError::Stale`](sapphire_serialize::CookedError::Stale).
    pub fn upgrade(bytes: &[u8]) -> Result<Option<AlignedVec>, ZoneError> {
        let found = sapphire_serialize::cooked::schema_version::<Self>(bytes)?;
        if found == Self::VERSION {
            return Ok(None);
        }
        let zone = match found {
            v8::VERSION => v8::read(bytes)?,
            v9::VERSION => v9::read(bytes)?,
            v10::VERSION => v10::read(bytes)?,
            v11::VERSION => v11::read(bytes)?,
            v12::VERSION => v12::read(bytes)?,
            v13::VERSION => v13::read(bytes)?,
            v14::VERSION => v14::read(bytes)?,
            v15::VERSION => v15::read(bytes)?,
            v16::VERSION => v16::read(bytes)?,
            v17::VERSION => v17::read(bytes)?,
            v18::VERSION => v18::read(bytes)?,
            v19::VERSION => v19::read(bytes)?,
            v20::VERSION => v20::read(bytes)?,
            v21::VERSION => v21::read(bytes)?,
            v22::VERSION => v22::read(bytes)?,
            v23::VERSION => v23::read(bytes)?,
            v24::VERSION => v24::read(bytes)?,
            v25::VERSION => v25::read(bytes)?,
            v26::VERSION => v26::read(bytes)?,
            v27::VERSION => v27::read(bytes)?,
            v28::VERSION => v28::read(bytes)?,
            v29::VERSION => v29::read(bytes)?,
            v30::VERSION => v30::read(bytes)?,
            v31::VERSION => v31::read(bytes)?,
            v32::VERSION => v32::read(bytes)?,
            v33::VERSION => v33::read(bytes)?,
            _ => return Err(sapphire_serialize::CookedError::Stale { found, current: Self::VERSION }.into()),
        };
        let cooked = zone.to_cooked()?;
        Self::read(&cooked)?;
        Ok(Some(cooked))
    }
}

fn native3(values: &rkyv::Archived<[f32; 3]>) -> [f32; 3] {
    values.each_ref().map(|value| value.to_native())
}

fn native4(values: &rkyv::Archived<[f32; 4]>) -> [f32; 4] {
    values.each_ref().map(|value| value.to_native())
}

impl ArchivedCookedSpawner {
    pub fn position(&self) -> [f32; 3] {
        native3(&self.position)
    }

    /// Its yaw in radians, as `ActorSpawn` takes it: an exact product, with no C math library in it.
    pub fn yaw(&self) -> f32 {
        self.yaw_degrees.to_native().to_radians()
    }
}

impl ArchivedCookedTrigger {
    pub fn position(&self) -> [f32; 3] {
        native3(&self.position)
    }
}

impl ArchivedCookedCheckpoint {
    pub fn position(&self) -> [f32; 3] {
        native3(&self.position)
    }

    /// Its yaw in radians, as `ActorSpawn` takes it: an exact product, with no C math library in it.
    pub fn yaw(&self) -> f32 {
        self.yaw_degrees.to_native().to_radians()
    }
}

impl ArchivedCookedVolume {
    pub fn to_native(&self) -> CookedVolume {
        match self {
            Self::Box { half_extents } => CookedVolume::Box { half_extents: native3(half_extents) },
            Self::Sphere { radius } => CookedVolume::Sphere { radius: radius.to_native() },
        }
    }

    /// Whether a point `offset` from the volume's center is inside it.
    pub fn holds(&self, offset: [f32; 3]) -> bool {
        match self.to_native() {
            CookedVolume::Box { half_extents } => (0..3).all(|axis| offset[axis].abs() <= half_extents[axis]),
            CookedVolume::Sphere { radius } => offset.iter().map(|v| v * v).sum::<f32>() <= radius * radius,
        }
    }
}

impl ArchivedPlaceContents {
    /// Around everything it holds, in the zone's space.
    pub fn bounds(&self) -> Bounds {
        Bounds { min: native3(&self.bounds_min), max: native3(&self.bounds_max) }
    }

    /// Its range in the presentation's instances.
    pub fn instances(&self) -> std::ops::Range<usize> {
        let first = self.first_instance.to_native() as usize;
        first..first + self.instance_count.to_native() as usize
    }

    /// Its range in the presentation's lights.
    pub fn lights(&self) -> std::ops::Range<usize> {
        let first = self.first_light.to_native() as usize;
        first..first + self.light_count.to_native() as usize
    }
}

impl ArchivedZoneCell {
    pub fn coord(&self) -> CellCoord {
        CellCoord { x: self.coord[0].to_native(), z: self.coord[1].to_native() }
    }
}

impl ArchivedCookedInstance {
    pub fn position(&self) -> [f32; 3] {
        native3(&self.position)
    }

    /// A unit quaternion: x, y, z, w.
    pub fn rotation(&self) -> [f32; 4] {
        native4(&self.rotation)
    }

    pub fn scale(&self) -> [f32; 3] {
        native3(&self.scale)
    }

    /// Where it stands in the zone's space: its scale, then its rotation, then its position, as the
    /// streamer places it and an editor's preview lays it out alike (M6 G2c).
    pub fn transform(&self) -> glam::Mat4 {
        glam::Mat4::from_scale_rotation_translation(
            glam::Vec3::from(self.scale()),
            glam::Quat::from_array(self.rotation()),
            glam::Vec3::from(self.position()),
        )
    }
}

impl ArchivedCookedLight {
    pub fn position(&self) -> [f32; 3] {
        native3(&self.position)
    }

    /// Linear RGB.
    pub fn color(&self) -> [f32; 3] {
        native3(&self.color)
    }

    /// Its flicker (M6 V3), if it has one.
    pub fn flicker(&self) -> Option<CookedFlicker> {
        self.flicker.as_ref().map(|flicker| CookedFlicker {
            amplitude: flicker.amplitude.to_native(),
            rate: flicker.rate.to_native(),
            seed: flicker.seed.to_native(),
        })
    }

    pub fn shape(&self) -> CookedLightShape {
        match &self.shape {
            ArchivedCookedLightShape::Point => CookedLightShape::Point,
            ArchivedCookedLightShape::Spot { direction, inner_angle, outer_angle, shadow } => {
                CookedLightShape::Spot {
                    direction: native3(direction),
                    inner_angle: inner_angle.to_native(),
                    outer_angle: outer_angle.to_native(),
                    shadow: *shadow,
                }
            }
        }
    }

    /// The half angle, in degrees, of a beam that goes with it (M6 V10, the [`beams`](crate::beams) module): its
    /// spot's outer angle, or [`POINT_DEGREES`](crate::beams::POINT_DEGREES) straight down from a point light.
    pub fn beam_degrees(&self) -> f32 {
        match &self.shape {
            ArchivedCookedLightShape::Point => crate::beams::POINT_DEGREES,
            ArchivedCookedLightShape::Spot { outer_angle, .. } => outer_angle.to_native().to_degrees(),
        }
    }
}

impl ArchivedCookedSpline {
    pub fn point(&self, index: usize) -> [f32; 3] {
        native3(&self.points[index])
    }
}

impl ArchivedCookedPatrol {
    /// Its points, in order.
    pub fn points(&self) -> impl Iterator<Item = [f32; 3]> + '_ {
        self.points.iter().map(native3)
    }
}

impl ArchivedCookedSpawner {
    /// What it walks: an ID in [`ArchivedZoneSimulation::patrols`], which [`ArchivedZone::validate`] checked.
    pub fn patrol(&self) -> Option<Name> {
        self.patrol.as_ref().map(|id| Name::from_u64(id.to_native()))
    }
}

impl ArchivedZonePresentation {
    pub fn grid(&self) -> Grid {
        Grid { cell_size: self.cell_size.to_native() }
    }

    /// The cell at `coord`, if it holds anything.
    pub fn cell_at(&self, coord: CellCoord) -> Option<&ArchivedZoneCell> {
        let index = self.cells.binary_search_by_key(&coord, ArchivedZoneCell::coord).ok()?;
        self.cells.get(index)
    }

    /// Whether the instance at `instance` (its index in [`ZonePresentation::instances`]) is far dressing (M6 W22b,
    /// [`ZonePresentation::far`]).
    #[must_use]
    pub fn is_far(&self, instance: usize) -> bool {
        self.far.as_slice().binary_search_by_key(&instance, |index| index.to_native() as usize).is_ok()
    }

    /// Whether its far dressing is the backdrop's instances, by ascending index, each once.
    fn validate_far(&self) -> Result<(), ZoneError> {
        let backdrop = self.backdrop.as_ref().map_or(0, |backdrop| backdrop.instances().end);
        let mut previous = None;
        for index in self.far.iter().map(|index| index.to_native() as usize) {
            let invalid = |problem: String| ZoneError::invalid(format!("far instance {index}"), problem);
            if index >= backdrop {
                return Err(invalid(format!("the backdrop holds the first {backdrop} instances")));
            }
            if previous.is_some_and(|previous| previous >= index) {
                return Err(invalid("out of order".to_owned()));
            }
            previous = Some(index);
        }
        Ok(())
    }
}

impl ArchivedZoneSimulation {
    /// The spawner named `name`.
    pub fn spawner(&self, name: Name) -> Option<&ArchivedCookedSpawner> {
        let index = self.spawners.binary_search_by_key(&name.as_u64(), |entry| entry.id.to_native()).ok()?;
        self.spawners.get(index)
    }

    /// The patrol named `name`.
    pub fn patrol(&self, name: Name) -> Option<&ArchivedCookedPatrol> {
        let index = self.patrols.binary_search_by_key(&name.as_u64(), |entry| entry.id.to_native()).ok()?;
        self.patrols.get(index)
    }

    /// The trigger named `name`.
    pub fn trigger(&self, name: Name) -> Option<&ArchivedCookedTrigger> {
        let index = self.triggers.binary_search_by_key(&name.as_u64(), |entry| entry.id.to_native()).ok()?;
        self.triggers.get(index)
    }

    /// The checkpoint named `name`.
    pub fn checkpoint(&self, name: Name) -> Option<&ArchivedCookedCheckpoint> {
        let index =
            self.checkpoints.binary_search_by_key(&name.as_u64(), |entry| entry.id.to_native()).ok()?;
        self.checkpoints.get(index)
    }
}

impl ArchivedZone {
    /// What loading the zone loads: what the simulation reads. These are the zone's dependencies in a
    /// pack, sorted, without repeats.
    pub fn references(&self) -> Vec<AssetId> {
        let simulation = &self.simulation;
        let colliders = simulation.colliders.as_ref().copied();
        let mut references: Vec<AssetId> = colliders
            .into_iter()
            .chain(simulation.navigation.as_ref().copied())
            .chain(simulation.encounters.iter().copied())
            .collect();
        references.sort_unstable();
        references.dedup();
        references
    }

    /// What the zone names without holding: the meshes of its cells, proxies and instances, its probe grid, its
    /// reflection probes, its sky material, its water's materials and meshes, its foliage's kinds and scatter
    /// sets and its far trees (M6 W16c), its terrain's layer table and tiles, its shelter tiles (M6 W6) and its
    /// props' meshes (M7 D3b), for the world to ask for and let go of, and for a packer to place. Sorted, without repeats.
    pub fn presentation_references(&self) -> Vec<AssetId> {
        let presentation = &self.presentation;
        let contents = presentation
            .backdrop
            .as_ref()
            .into_iter()
            .chain(presentation.cells.iter().map(|cell| &cell.contents));
        let meshes = contents.filter_map(|contents| contents.mesh.as_ref().copied());
        let proxies = presentation.proxies.iter().filter_map(|proxy| proxy.as_ref().copied());
        let instances = presentation.instances.iter().map(|instance| instance.mesh);
        let probes = presentation.probes.as_ref().copied();
        let reflections = presentation.reflections.as_ref().copied();
        let sky = presentation.sky.as_ref().copied();
        let water = presentation.water.iter().flat_map(|surface| {
            surface.material.as_ref().copied().into_iter().chain(surface.mesh.as_ref().copied())
        });
        let foliage = presentation.foliage.as_ref().into_iter().flat_map(|foliage| {
            std::iter::once(foliage.foliage).chain(foliage.cells.iter().map(|cell| cell.scatter))
        });
        let far_trees = presentation.far_trees.as_ref().copied();
        let terrain =
            presentation.terrain.as_ref().into_iter().flat_map(ArchivedCookedZoneTerrain::references);
        let shelter = presentation.shelter.as_ref().into_iter().flat_map(|shelter| shelter.cells.iter());
        let shelter = shelter.map(|cell| cell.tile);
        let props = presentation.props.iter().map(|look| look.mesh);
        let mut references: Vec<AssetId> = meshes
            .chain(proxies)
            .chain(instances)
            .chain(probes)
            .chain(reflections)
            .chain(sky)
            .chain(water)
            .chain(foliage)
            .chain(far_trees)
            .chain(terrain)
            .chain(shelter)
            .chain(props)
            .collect();
        references.sort_unstable();
        references.dedup();
        references
    }

    /// The digest a replay pins: of everything the simulation reads of this zone, itself and the cooked
    /// bytes of what it references, which `read` hands over by ID. Moving a spawner or saving a
    /// collider changes it; moving a cell's mesh doesn't.
    ///
    /// It hashes values rather than the archive: floats by their bits, integers little-endian, lists
    /// with their lengths, in the archive's order, which IDs fix. A collider set goes in as its cooked
    /// bytes, as `.scol` is the same on every target. `tests::digest_pins` holds this across
    /// architectures.
    pub fn simulation_digest<'a>(
        &self,
        read: impl FnMut(AssetId) -> Option<&'a [u8]>,
    ) -> Result<u64, ZoneError> {
        self.digest(read, true)
    }

    /// [`Self::simulation_digest`] without the navmesh, for a simulation that takes that apart: its
    /// `tables_hash` holds a navmesh's own digest once it's been given one, and a run that isn't given
    /// the one a zone names reads nothing of it.
    pub fn digest_without_navigation<'a>(
        &self,
        read: impl FnMut(AssetId) -> Option<&'a [u8]>,
    ) -> Result<u64, ZoneError> {
        self.digest(read, false)
    }

    fn digest<'a>(
        &self,
        mut read: impl FnMut(AssetId) -> Option<&'a [u8]>,
        navigation: bool,
    ) -> Result<u64, ZoneError> {
        let simulation = &self.simulation;
        let mut digest = Digest::new();
        digest.bytes(b"sapphire zone simulation");
        digest.u32(ZoneSimulation::VERSION);

        digest.u32(simulation.spawners.len() as u32);
        for spawner in simulation.spawners.iter() {
            digest.u64(spawner.id.to_native());
            digest.floats(&spawner.position());
            digest.floats(&[spawner.yaw_degrees.to_native()]);
            digest.bytes(spawner.spawns.as_bytes());
            digest.u64(spawner.patrol().map_or(0, Name::as_u64));
        }
        digest.u32(simulation.patrols.len() as u32);
        for patrol in simulation.patrols.iter() {
            digest.u64(patrol.id.to_native());
            digest.u32(patrol.points.len() as u32);
            for point in patrol.points() {
                digest.floats(&point);
            }
            digest.u32(u32::from(patrol.closed));
        }
        digest.u32(simulation.triggers.len() as u32);
        for trigger in simulation.triggers.iter() {
            digest.u64(trigger.id.to_native());
            digest.floats(&trigger.position());
            digest.volume(trigger.volume.to_native());
            digest.bytes(trigger.event.as_bytes());
        }
        digest.u32(simulation.checkpoints.len() as u32);
        for checkpoint in simulation.checkpoints.iter() {
            digest.u64(checkpoint.id.to_native());
            digest.floats(&checkpoint.position());
            digest.floats(&[checkpoint.yaw_degrees.to_native()]);
            digest.volume(checkpoint.volume.to_native());
        }
        let mut referenced = |what: &'static str, id: AssetId, digest: &mut Digest| {
            digest.bytes(&id.to_bytes());
            digest.bytes(read(id).ok_or(ZoneError::NotLoaded { what, id })?);
            Ok::<(), ZoneError>(())
        };
        digest.u32(u32::from(simulation.colliders.is_some()));
        if let Some(id) = simulation.colliders.as_ref() {
            referenced("collider set", *id, &mut digest)?;
        }
        if navigation {
            digest.u32(u32::from(simulation.navigation.is_some()));
            if let Some(id) = simulation.navigation.as_ref() {
                referenced("navmesh", *id, &mut digest)?;
            }
        }
        digest.u32(simulation.encounters.len() as u32);
        for id in simulation.encounters.iter() {
            referenced("encounter", *id, &mut digest)?;
        }
        digest.u32(simulation.exits.len() as u32);
        for exit in simulation.exits.iter() {
            digest.u64(exit.id.to_native());
            digest.bytes(&exit.to.to_bytes());
            digest.bytes(exit.pack.as_bytes());
            digest.u64(exit.arrive.to_native());
        }
        // Only a zone with water writes this, so every zone without has the digest it had before water was.
        if !simulation.water.is_empty() {
            digest.bytes(b"water");
            digest.u32(simulation.water.len() as u32);
            for body in simulation.water.iter() {
                digest.water(body);
            }
        }
        // Likewise for terrain (M6 W12a): every cell's heights and holes, the same from every cook.
        if let Some(terrain) = simulation.terrain.as_ref() {
            digest.bytes(b"terrain");
            digest.terrain(terrain);
        }
        // And for grapple anchors (M6 A18): only a zone with some writes them.
        if !simulation.anchors.is_empty() {
            digest.bytes(b"anchors");
            digest.u32(simulation.anchors.len() as u32);
            for anchor in simulation.anchors.iter() {
                digest.u64(anchor.id.to_native());
                digest.floats(&anchor.position());
                digest.floats(&[anchor.reach.to_native()]);
                match anchor.facing() {
                    Some(facing) => {
                        digest.u32(1);
                        digest.floats(&facing);
                    }
                    None => digest.u32(0),
                }
            }
        }
        // And for props (M7 D3b). A name is its ID's.
        if !simulation.props.is_empty() {
            digest.bytes(b"props");
            digest.u32(simulation.props.len() as u32);
            for prop in simulation.props.iter() {
                digest.u64(prop.id.to_native());
                digest.floats(&prop.position());
                digest.floats(&prop.rotation());
                match &prop.shape {
                    ArchivedPropShape::Box { half_extents } => {
                        digest.u32(0);
                        digest.floats(&half_extents.each_ref().map(|value| value.to_native()));
                    }
                    ArchivedPropShape::Sphere { radius } => {
                        digest.u32(1);
                        digest.floats(&[radius.to_native()]);
                    }
                    ArchivedPropShape::Capsule { half_height, radius } => {
                        digest.u32(2);
                        digest.floats(&[half_height.to_native(), radius.to_native()]);
                    }
                }
                digest.u32(u32::from(prop.light));
                digest.floats(&[
                    prop.mass.to_native(),
                    prop.friction.to_native(),
                    prop.restitution.to_native(),
                ]);
            }
        }
        Ok(digest.finish())
    }

    /// Checks everything the runtime reads, whatever wrote these bytes.
    pub fn validate(&self) -> Result<(), ZoneError> {
        self.validate_simulation()?;
        self.validate_presentation()
    }

    fn validate_simulation(&self) -> Result<(), ZoneError> {
        let simulation = &self.simulation;
        check_count("spawners", simulation.spawners.len())?;
        let spawners = simulation.spawners.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
        check_ids("spawners", spawners)?;
        for spawner in simulation.spawners.iter() {
            let invalid =
                |problem| ZoneError::invalid(format!("spawner `{}`", spawner.name.as_str()), problem);
            check_position(spawner.position()).map_err(invalid)?;
            check_finite(spawner.yaw_degrees.to_native()).map_err(invalid)?;
            check_name(spawner.spawns.as_str()).map_err(invalid)?;
        }
        check_count("patrols", simulation.patrols.len())?;
        let patrols = simulation.patrols.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
        check_ids("patrols", patrols)?;
        for patrol in simulation.patrols.iter() {
            check_points(patrol.points.len(), |point| native3(&patrol.points[point])).map_err(|problem| {
                ZoneError::invalid(format!("patrol `{}`", patrol.name.as_str()), problem)
            })?;
        }
        for spawner in simulation.spawners.iter() {
            if let Some(patrol) = spawner.patrol()
                && simulation.patrol(patrol).is_none()
            {
                let problem = "walks a patrol the zone doesn't hold";
                return Err(ZoneError::invalid(format!("spawner `{}`", spawner.name.as_str()), problem));
            }
        }
        check_count("triggers", simulation.triggers.len())?;
        let triggers = simulation.triggers.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
        check_ids("triggers", triggers)?;
        for trigger in simulation.triggers.iter() {
            let invalid =
                |problem| ZoneError::invalid(format!("trigger `{}`", trigger.name.as_str()), problem);
            check_position(trigger.position()).map_err(invalid)?;
            trigger.volume.to_native().check().map_err(invalid)?;
            check_name(trigger.event.as_str()).map_err(invalid)?;
        }
        check_count("checkpoints", simulation.checkpoints.len())?;
        let checkpoints =
            simulation.checkpoints.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
        check_ids("checkpoints", checkpoints)?;
        for checkpoint in simulation.checkpoints.iter() {
            let invalid =
                |problem| ZoneError::invalid(format!("checkpoint `{}`", checkpoint.name.as_str()), problem);
            check_position(checkpoint.position()).map_err(invalid)?;
            check_finite(checkpoint.yaw_degrees.to_native()).map_err(invalid)?;
            checkpoint.volume.to_native().check().map_err(invalid)?;
        }
        check_count("encounters", simulation.encounters.len())?;
        check_ascending("encounters", simulation.encounters.as_slice())?;
        check_count("exits", simulation.exits.len())?;
        let exits = simulation.exits.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
        check_ids("exits", exits)?;
        for exit in simulation.exits.iter() {
            let invalid = |problem| ZoneError::invalid(format!("exit `{}`", exit.name.as_str()), problem);
            check_name(exit.pack.as_str()).map_err(invalid)?;
        }
        validate_water(simulation)?;
        crate::anchors::validate(simulation)?;
        crate::props::validate(simulation)?;
        self.validate_terrain()
    }

    /// Whether its terrain's field is one a cook would write on its grid, and its tiles one for each of its cells.
    fn validate_terrain(&self) -> Result<(), ZoneError> {
        match (self.simulation.terrain.as_ref(), self.presentation.terrain.as_ref()) {
            (None, None) => Ok(()),
            (Some(field), Some(tiles)) => {
                field.validate(self.presentation.grid())?;
                tiles.validate(field)
            }
            _ => Err(ZoneError::invalid("terrain", "it's in one half of the zone and not the other")),
        }
    }

    fn validate_presentation(&self) -> Result<(), ZoneError> {
        let presentation = &self.presentation;
        let grid = presentation.grid();
        grid.check().map_err(|problem| ZoneError::invalid("cell_size", problem))?;
        check_count("cells", presentation.cells.len())?;
        check_count("instances", presentation.instances.len())?;
        check_count("lights", presentation.lights.len())?;
        if !presentation.proxies.is_empty() && presentation.proxies.len() != presentation.cells.len() {
            let problem = format!("{} for {} cells", presentation.proxies.len(), presentation.cells.len());
            return Err(ZoneError::invalid("proxies", problem));
        }

        for (index, instance) in presentation.instances.iter().enumerate() {
            let invalid = |problem| ZoneError::invalid(format!("instance {index}"), problem);
            check_position(instance.position()).map_err(invalid)?;
            check_scale(instance.scale()).map_err(invalid)?;
            let rotation = instance.rotation();
            let length = rotation.iter().map(|v| v * v).sum::<f32>();
            if !length.is_finite() || (length - 1.0).abs() > 1e-3 {
                return Err(invalid(format!("rotation {rotation:?} isn't unit length")));
            }
        }
        for (index, light) in presentation.lights.iter().enumerate() {
            let invalid = |problem| ZoneError::invalid(format!("light {index}"), problem);
            check_position(light.position()).map_err(invalid)?;
            check_color(light.color()).map_err(invalid)?;
            check_positive(light.intensity.to_native()).map_err(invalid)?;
            check_positive(light.range.to_native()).map_err(invalid)?;
            if let CookedLightShape::Spot { direction, inner_angle, outer_angle, .. } = light.shape() {
                check_spot(direction, inner_angle, outer_angle).map_err(invalid)?;
            }
            if let Some(flicker) = light.flicker() {
                let flicker = crate::LightFlicker { amplitude: flicker.amplitude, rate: flicker.rate };
                flicker
                    .check()
                    .map_err(|(name, problem)| invalid(format!("its `flicker.{name}`: {problem}")))?;
            }
        }

        // The places share out the instances and lights in order, exactly.
        let mut instances = 0;
        let mut lights = 0;
        let mut previous: Option<CellCoord> = None;
        if let Some(backdrop) = presentation.backdrop.as_ref() {
            check_contents("backdrop", backdrop, presentation, &mut instances, &mut lights)?;
        }
        for cell in presentation.cells.iter() {
            let coord = cell.coord();
            let name = format!("cell ({}, {})", coord.x, coord.z);
            if previous.is_some_and(|previous| previous >= coord) {
                return Err(ZoneError::invalid(name, "out of order"));
            }
            previous = Some(coord);
            check_contents(&name, &cell.contents, presentation, &mut instances, &mut lights)?;
            let bounds = cell.contents.bounds();
            if let Some(reach) = grid.overreach(coord, bounds) {
                let problem = format!("its bounds reach {reach} m past it, more than a cell");
                return Err(ZoneError::invalid(name, problem));
            }
            let positions = cell.contents.instances().map(|index| presentation.instances[index].position());
            let lights_at = cell.contents.lights().map(|index| presentation.lights[index].position());
            if positions.chain(lights_at).any(|position| grid.cell_of(position) != coord) {
                return Err(ZoneError::invalid(name, "holds an instance or light from another cell"));
            }
        }
        if instances != presentation.instances.len() {
            let problem = format!("places hold {instances} of {}", presentation.instances.len());
            return Err(ZoneError::invalid("instances", problem));
        }
        if lights != presentation.lights.len() {
            let problem = format!("places hold {lights} of {}", presentation.lights.len());
            return Err(ZoneError::invalid("lights", problem));
        }

        check_count("splines", presentation.splines.len())?;
        let splines = presentation.splines.iter().map(|entry| (entry.id.to_native(), entry.name.as_str()));
        check_ids("splines", splines)?;
        for spline in presentation.splines.iter() {
            check_points(spline.points.len(), |index| spline.point(index)).map_err(|problem| {
                ZoneError::invalid(format!("spline `{}`", spline.name.as_str()), problem)
            })?;
        }
        if let Some(wind) = presentation.wind.as_ref() {
            wind.to_native().check().map_err(|problem| ZoneError::invalid("wind", problem))?;
        }
        if let Some(weather) = presentation.weather.as_ref() {
            weather.to_native().check().map_err(|problem| ZoneError::invalid("weather", problem))?;
        }
        if let Some(fog) = presentation.fog.as_ref() {
            fog.to_native().check().map_err(|problem| ZoneError::invalid("fog", problem))?;
        }
        if let Some(froxels) = presentation.froxels.as_ref() {
            froxels.to_native().check().map_err(|problem| ZoneError::invalid("froxels", problem))?;
        }
        crate::rooms::validate(presentation)?;
        crate::weather::validate(presentation)?;
        crate::atmosphere::validate(presentation)?;
        crate::wind_volumes::validate(presentation)?;
        crate::fog_volumes::validate(presentation)?;
        crate::floaters::validate(presentation)?;
        presentation.validate_far()?;
        crate::surfaces::validate(presentation)?;
        crate::sounds::validate(presentation)?;
        crate::effects::validate(presentation)?;
        crate::ambience::validate(presentation)?;
        crate::shelter::validate(presentation)?;
        presentation.validate_beams()?;
        crate::props::validate_looks(self)?;
        self.validate_foliage()?;
        self.validate_water_surfaces()
    }

    /// Whether its scatter sets are at most [`MAX_CELLS`](crate::foliage::MAX_CELLS), by ascending cell, each
    /// once, and its far trees (M6 W16c) are a foliage's.
    fn validate_foliage(&self) -> Result<(), ZoneError> {
        let Some(foliage) = self.presentation.foliage.as_ref() else {
            if self.presentation.far_trees.is_some() {
                return Err(ZoneError::invalid("far_trees", "a zone without foliage has no far trees"));
            }
            return Ok(());
        };
        if foliage.cells.len() > crate::foliage::MAX_CELLS {
            let problem = format!("{} scatter sets is more than a zone may hold", foliage.cells.len());
            return Err(ZoneError::invalid("foliage", problem));
        }
        let coords = foliage.cells.iter().map(|cell| cell.coord.each_ref().map(|value| value.to_native()));
        let coords: Vec<[i32; 2]> = coords.collect();
        if coords.windows(2).any(|pair| pair[0] >= pair[1]) {
            return Err(ZoneError::invalid(
                "foliage",
                "its scatter sets aren't by ascending cell, each once",
            ));
        }
        Ok(())
    }

    /// Whether each body has one surface, in the simulation's order, with a margin a cook would write and a
    /// probe only where the zone has reflections, at a place a zone's probes can have, and a reading only for a
    /// river, one its points can have ([`crate::water::river`]).
    fn validate_water_surfaces(&self) -> Result<(), ZoneError> {
        let (volumes, surfaces) = (&self.simulation.water, &self.presentation.water);
        if volumes.len() != surfaces.len() {
            let problem = format!("{} surfaces for {} bodies", surfaces.len(), volumes.len());
            return Err(ZoneError::invalid("water", problem));
        }
        for (volume, surface) in volumes.iter().zip(surfaces.iter()) {
            let invalid =
                |problem: String| ZoneError::invalid(format!("water `{}`", volume.name.as_str()), problem);
            if surface.id != volume.id {
                return Err(invalid("its surface is another body's".to_owned()));
            }
            check_shore_margin(surface.shore_margin.to_native()).map_err(invalid)?;
            if let Some(probe) = surface.probe.as_ref().map(|probe| probe.to_native()) {
                if self.presentation.reflections.is_none() {
                    return Err(invalid("it reflects a probe, and the zone has none".to_owned()));
                }
                // A place among the baked probes, held under the most a zone may hold. The zone can't see
                // how many its reflections asset baked, so a reader checks the place against that count.
                if !usize::try_from(probe).is_ok_and(|place| place < MAX_PROBES) {
                    return Err(invalid(format!(
                        "it reflects probe {probe}, past the {MAX_PROBES} a zone may hold"
                    )));
                }
            }
            if let Some(river) = surface.river.as_ref() {
                let ArchivedWaterShape::River { points } = &volume.shape else {
                    return Err(invalid("it has a river's reading, and isn't a river".to_owned()));
                };
                river
                    .validate_points(points)
                    .map_err(|problem| crate::water::river::invalid(&volume.name, problem))?;
            }
        }
        Ok(())
    }
}

/// Whether the simulation's water is what a document's check and cook would make: few enough bodies and one
/// sea, each shape one the query can answer over, and bounds exactly the ones its shape has, since the query
/// trusts them to skip a body.
fn validate_water(simulation: &ArchivedZoneSimulation) -> Result<(), ZoneError> {
    if simulation.water.len() > MAX_BODIES {
        let problem =
            format!("{} bodies is more than the {MAX_BODIES} a zone may hold", simulation.water.len());
        return Err(ZoneError::invalid("water", problem));
    }
    check_ids("water", simulation.water.iter().map(|entry| (entry.id.to_native(), entry.name.as_str())))?;
    let mut seas = 0;
    for body in simulation.water.iter() {
        let invalid =
            |problem: String| ZoneError::invalid(format!("water `{}`", body.name.as_str()), problem);
        let shape = rkyv::deserialize::<WaterShape, rkyv::rancor::Error>(&body.shape)
            .map_err(|error| invalid(error.to_string()))?;
        shape.check().map_err(|(field, problem)| invalid(format!("{field}: {problem}")))?;
        if body.bounds() != shape.bounds() {
            return Err(invalid(format!("bounds {:?} aren't its shape's", body.bounds())));
        }
        if matches!(body.shape, ArchivedWaterShape::Ocean { .. }) {
            seas += 1;
            if seas > 1 {
                return Err(invalid("a zone has one sea at most".to_owned()));
            }
        }
    }
    Ok(())
}

fn check_count(list: &str, count: usize) -> Result<(), ZoneError> {
    if count > MAX_ENTRIES {
        return Err(ZoneError::invalid(list, format!("{count} is more than the {MAX_ENTRIES} it may hold")));
    }
    Ok(())
}

/// Whether a place's bounds are real and its ranges start where the last place's ended and stay within
/// their lists, moving the running counts past them.
fn check_contents(
    name: &str,
    contents: &ArchivedPlaceContents,
    presentation: &ArchivedZonePresentation,
    instances: &mut usize,
    lights: &mut usize,
) -> Result<(), ZoneError> {
    if !contents.bounds().is_valid() {
        return Err(ZoneError::invalid(name, format!("bounds {:?} aren't a box", contents.bounds())));
    }
    if contents.first_instance.to_native() as usize != *instances
        || contents.first_light.to_native() as usize != *lights
    {
        return Err(ZoneError::invalid(name, "its ranges don't start where the last place's ended"));
    }
    *instances = contents.instances().end;
    *lights = contents.lights().end;
    if *instances > presentation.instances.len() || *lights > presentation.lights.len() {
        return Err(ZoneError::invalid(name, "its ranges run past the lists"));
    }
    Ok(())
}

/// Whether entries' names are good and each's ID is its name's hash, ascending: what looking one up by
/// a [`Name`] leans on, and what makes a save's ID mean the same thing again.
pub(crate) fn check_ids<'a>(
    list: &str,
    entries: impl Iterator<Item = (u64, &'a str)>,
) -> Result<(), ZoneError> {
    let mut previous = None;
    for (id, name) in entries {
        let invalid = |problem: String| ZoneError::invalid(format!("{list} `{name}`"), problem);
        check_name(name).map_err(invalid)?;
        if id != Name::new(name).as_u64() {
            return Err(invalid("its ID isn't its name's hash".to_owned()));
        }
        if previous.is_some_and(|previous| previous >= id) {
            return Err(invalid("out of order".to_owned()));
        }
        previous = Some(id);
    }
    Ok(())
}

fn check_ascending(list: &str, ids: &[AssetId]) -> Result<(), ZoneError> {
    if ids.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ZoneError::invalid(list, "out of order"));
    }
    Ok(())
}

/// The digest's writer: each value's bytes, with what keeps two sequences of values from reading the
/// same.
struct Digest(Xxh3);

impl Digest {
    fn new() -> Self {
        Self(Xxh3::new())
    }

    fn u32(&mut self, value: u32) {
        self.0.update(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.0.update(&value.to_le_bytes());
    }

    fn floats(&mut self, values: &[f32]) {
        for value in values {
            self.u32(value.to_bits());
        }
    }

    /// Its shape's tag, then its extents.
    fn volume(&mut self, volume: CookedVolume) {
        match volume {
            CookedVolume::Box { half_extents } => {
                self.u32(0);
                self.floats(&half_extents);
            }
            CookedVolume::Sphere { radius } => {
                self.u32(1);
                self.floats(&[radius]);
            }
        }
    }

    /// A water body's ID, its shape's tag and values, its surface and whether it swims. Its bounds follow from
    /// its shape, and its name from its ID.
    fn water(&mut self, body: &ArchivedCookedWaterVolume) {
        self.u64(body.id.to_native());
        match &body.shape {
            ArchivedWaterShape::Lake { outline, height } => {
                self.u32(0);
                self.u32(outline.len() as u32);
                for point in outline.iter() {
                    self.floats(&point.each_ref().map(|value| value.to_native()));
                }
                self.floats(&[height.to_native()]);
            }
            ArchivedWaterShape::River { points } => {
                self.u32(1);
                self.u32(points.len() as u32);
                for point in points.iter() {
                    let point = point.to_native();
                    self.floats(&point.at);
                    self.floats(&[point.width, point.speed]);
                }
            }
            ArchivedWaterShape::Ocean { height } => {
                self.u32(2);
                self.floats(&[height.to_native()]);
            }
        }
        self.u32(u32::from(body.surface() == WaterSurface::Frozen));
        self.u32(u32::from(body.swim));
    }

    /// Its spacing, side and range, then each cell's coordinates, heights and holes, in order.
    fn terrain(&mut self, terrain: &ArchivedCookedTerrainField) {
        self.floats(&[terrain.spacing.to_native()]);
        self.u32(terrain.side.to_native());
        self.floats(&[terrain.height_min.to_native(), terrain.height_max.to_native()]);
        self.u32(terrain.cells.len() as u32);
        for cell in terrain.cells.iter() {
            let [x, z] = cell.coord();
            self.u32(x as u32);
            self.u32(z as u32);
            // Archived cells already carry the canonical little-endian bytes. Heights are
            // length-prefixed in bytes, holes in words.
            self.bytes(bytemuck::cast_slice::<rend::u16_le, _>(&cell.heights));
            self.u32(cell.holes.len() as u32);
            self.0.update(bytemuck::cast_slice::<rend::u32_le, _>(&cell.holes));
        }
    }

    /// With their length, so what follows can't read as part of them.
    fn bytes(&mut self, bytes: &[u8]) {
        self.u64(bytes.len() as u64);
        self.0.update(bytes);
    }

    fn finish(self) -> u64 {
        self.0.digest()
    }
}

#[cfg(test)]
mod tests {
    use sapphire_colliders::ColliderDocument;

    use super::*;
    use crate::atmosphere::AtmosphereVolume;
    use crate::document::{Volume, ZoneDocument, ZoneGeometry};
    use crate::grid::Place;
    use crate::props::{PropKind, PropShape, ZoneProp};
    use crate::rooms::{MAX_ROOMS, ZoneRoom};
    use crate::shape::ZoneShape;
    use crate::surfaces::{ColliderSurface, CookedLayerSurface, Print, Refill, SurfaceKind, ZoneSurfaces};
    use crate::water::{RiverPoint, WaterBody, WaterKind, WaterVolumes};
    use crate::weather::{
        ArchivedWeatherSlot, WeatherChoice, WeatherOverride, WeatherRegion, WeatherSlot, ZoneWeatherPlan,
    };
    use crate::wind_volumes::{WindKind, ZoneWindVolume};

    const COLLIDERS: AssetId = AssetId::from_text("0aec06e8-ef8a-4f60-8dce-1e159cc277fa");
    const MESH: AssetId = AssetId::from_text("e94f690f-38e2-4630-aeb3-4d34d06fc233");
    const CELL_MESH: AssetId = AssetId::from_text("44f04da1-31ba-4d3f-9e65-3e38a30fff43");
    const BACKDROP_MESH: AssetId = AssetId::from_text("1e7721b7-7898-4d83-8d21-3ff9c59e5b6c");
    const PROBES: AssetId = AssetId::from_text("9df1c80b-9d2d-4100-a6cc-a16331f57cb5");
    const OTHER_ZONE: AssetId = AssetId::from_text("e8c21831-7d98-4a79-b592-912b806cf3e2");
    const NAVIGATION: AssetId = AssetId::from_text("6d7b7a5c-8c5e-4d7f-9b0e-3a1f2c4d5e6f");
    const SKY: AssetId = AssetId::from_text("5d1c7a2e-90b4-4e3f-8c61-2a7f0d9b4e15");
    const REFLECTIONS: AssetId = AssetId::from_text("0b3f6c1d-7a52-4e98-b4d1-93c2e8f05a67");
    const WATER_MATERIAL: AssetId = AssetId::from_text("7c2e9a41-5b3d-4f08-a6e1-0d94b2c7f318");

    fn document() -> ZoneDocument {
        ZoneDocument::from_ron(&format!(
            r#"(
                type: "sapphire::zone::ZoneDocument",
                version: 1,
                data: (
                    grid: (cell_size: 32.0),
                    instances: [
                        (mesh: "{MESH}", at: (40.0, 0.0, -9.0), turn: 30.0),
                        (mesh: "{MESH}", at: (-3.0, 0.0, 70.0), scale: (2.0, 2.0, 2.0)),
                        (mesh: "{MESH}", at: (900.0, 0.0, 900.0), backdrop: true),
                    ],
                    lights: [
                        (position: (41.0, 2.5, -8.0), color: (1.0, 0.7, 0.4), intensity: 6.0, range: 9.0, at_night: true),
                        (
                            position: (-2.0, 3.0, 71.0), color: (1.0, 1.0, 1.0), intensity: 1.0, range: 4.0,
                            shape: Spot(direction: (0.0, -1.0, 0.0), inner_degrees: 20.0, outer_degrees: 30.0),
                        ),
                    ],
                    probes: Some("{PROBES}"),
                    reflections: [(name: "gate", position: (3.2, 1.6, -20.0), parallax: (min: (-6.0, 0.0, -30.0), max: (12.0, 9.0, -10.0)))],
                    sky: Some("{SKY}"),
                    wind: Some((direction: (1.0, 0.0, 0.0), strength: 0.5, gustiness: 0.2)),
                    weather: Some((wetness: 0.6, puddles: 0.3)),
                    fog: Some((density: 1.5, height_base: Some(-0.5))),
                    colliders: Some("{COLLIDERS}"),
                    navigation: Some((min: (-64.0, -64.0), max: (64.0, 64.0))),
                    spawners: [
                        (name: "player_start", position: (0.1, 0.0, 3.3), yaw_degrees: 180.0, spawns: "player"),
                        (name: "north_gate", position: (0.7, 0.2, -17.3), yaw_degrees: 33.3, spawns: "warrior", patrol: "gate_walk"),
                    ],
                    triggers: [
                        (name: "gate", position: (3.2, 1.0, -18.0), volume: Box(half_extents: (3.0, 2.0, 1.0)), event: "gate_entered"),
                        (name: "well", position: (0.3, 0.1, 0.7), volume: Sphere(radius: 2.5), event: "well_entered"),
                    ],
                    checkpoints: [
                        (name: "gate_steps", position: (3.2, 0.0, -14.0), yaw_degrees: 180.0, volume: Sphere(radius: 2.0)),
                        (name: "well_side", position: (1.5, 0.0, 1.0), volume: Box(half_extents: (1.0, 1.5, 1.0))),
                    ],
                    splines: [
                        (name: "street_rail", points: [(3.2, 2.0, -20.0), (3.2, 2.5, -40.0)]),
                        (name: "gate_walk", points: [(0.7, 0.2, -17.3), (0.7, 0.2, -25.0)], closed: true),
                    ],
                    exits: [
                        (name: "to_market", to: "{OTHER_ZONE}", arrive: "from_town", prefetch: true),
                        (name: "to_docks", to: "{OTHER_ZONE}", arrive: "player_start"),
                    ],
                ),
            )"#
        ))
        .expect("a good document")
    }

    fn zone() -> Zone {
        cook(&document())
    }

    /// [`zone`] with water: a moat reflecting the gate's probe, a brook nobody swims in and the sea.
    fn water_zone() -> Zone {
        let mut document = document();
        document.water = water_bodies();
        cook(&document)
    }

    /// [`water_zone`]'s bodies.
    fn water_bodies() -> Vec<WaterBody> {
        vec![
            WaterBody {
                name: "moat".to_owned(),
                shape: WaterShape::Lake {
                    outline: vec![[-10.0, -30.0], [10.0, -30.0], [10.0, -24.0], [-10.0, -24.0]],
                    height: -0.5,
                },
                surface: WaterSurface::Liquid,
                material: Some(WATER_MATERIAL),
                swim: true,
                probe: Some("gate".to_owned()),
                shore_margin: 2.0,
            },
            WaterBody {
                name: "brook".to_owned(),
                shape: WaterShape::River {
                    points: vec![
                        RiverPoint { at: [20.0, 1.0, -40.0], width: 2.0, speed: 1.0 },
                        RiverPoint { at: [24.0, 0.5, -20.0], width: 3.0, speed: 1.5 },
                    ],
                },
                surface: WaterSurface::Liquid,
                material: None,
                swim: false,
                probe: None,
                shore_margin: 1.0,
            },
            WaterBody {
                name: "sea".to_owned(),
                shape: WaterShape::Ocean { height: -3.0 },
                surface: WaterSurface::Liquid,
                material: Some(WATER_MATERIAL),
                swim: true,
                probe: None,
                shore_margin: 4.0,
            },
        ]
    }

    /// What a cook makes of [`document`]'s geometry.
    fn geometry() -> ZoneGeometry {
        let boxed = |min: [f32; 3], max: [f32; 3]| Bounds { min, max };
        ZoneGeometry {
            meshes: [
                (Place::Backdrop, (BACKDROP_MESH, boxed([-2000.0, -1.0, -2000.0], [2000.0, 40.0, 2000.0]))),
                (
                    Place::Cell(CellCoord { x: 1, z: -1 }),
                    (CELL_MESH, boxed([33.0, 0.0, -30.0], [60.0, 9.0, -2.0])),
                ),
            ]
            .into(),
            instances: vec![
                boxed([38.0, 0.0, -11.0], [42.0, 5.0, -7.0]),
                boxed([-5.0, 0.0, 68.0], [-1.0, 8.0, 72.0]),
                boxed([800.0, 0.0, 800.0], [1000.0, 300.0, 1000.0]),
            ],
            day: Some("a day's text".to_owned()),
            rigs: None,
            weather: None,
            navigation: Some(NAVIGATION),
            exit_packs: vec!["zone_market".to_owned(), "zone_market".to_owned()],
            reflections: Some(REFLECTIONS),
            foliage: None,
            volume_looks: Vec::new(),
            ambience: Vec::new(),
            joined_colliders: None,
            water: std::collections::BTreeMap::new(),
            rivers: std::collections::BTreeMap::new(),
            terrain: None,
            terrain_layers: Vec::new(),
            proxies: std::collections::BTreeMap::new(),
            shelter: None,
            far_trees: None,
            prop_kinds: Vec::new(),
        }
    }

    fn cook(document: &ZoneDocument) -> Zone {
        document.cook(geometry()).expect("cooks")
    }

    fn colliders() -> AlignedVec {
        ColliderDocument::from_ron(
            r#"(type: "sapphire::colliders::ColliderDocument", version: 1, data: (colliders: [
                (name: "ground", shape: Box(half_extents: (20.3, 0.5, 20.7)), position: (0.1, -0.5, 0.3)),
                (name: "crate", shape: Box(half_extents: (0.5, 0.5, 0.5)), position: (2.0, 0.5, 1.0),
                    rotation: AxisAngle(axis: (0.0, 1.0, 0.0), degrees: 33.3)),
            ]))"#,
        )
        .expect("parses")
        .cook()
        .expect("cooks")
        .to_cooked()
        .expect("writes")
    }

    /// Far dressing (M6 W22b) is every cook's, flagged by its instance's index in the presentation: the zone's other
    /// instances, its places and its simulation are as they were without the flag.
    #[test]
    fn far_dressing_is_flagged_and_kept() {
        let mut document = document();
        document.instances[2].far = true;
        let zone = cook(&document);
        let bytes = zone.to_cooked().expect("writes");
        let read = Zone::read(&bytes).expect("reads");
        let far: Vec<u32> = read.presentation.far.iter().map(|index| index.to_native()).collect();
        assert_eq!(far.len(), 1);
        assert_eq!(read.presentation.instances[far[0] as usize].position(), [900.0, 0.0, 900.0]);
        assert!(read.presentation.is_far(far[0] as usize) && !read.presentation.is_far(far[0] as usize + 1));
        let plain = zone_bytes();
        let plain = Zone::read(&plain).expect("reads");
        assert!(plain.presentation.far.is_empty(), "a zone with no far dressing flags none");
        assert_eq!(read.presentation.instances.len(), plain.presentation.instances.len(), "kept");
        assert_eq!(cook(&document).simulation, cook(&self::document()).simulation, "presentation alone");
    }

    /// A cooked zone's far dressing the document would refuse is refused: out of the backdrop, out of order, or
    /// past its instances.
    #[test]
    fn cooked_far_dressing_the_document_would_refuse_is_refused() {
        type Tamper = fn(&mut Vec<u32>);
        let cases: [(&str, Tamper); 3] = [
            ("a cell's", |far| far[0] = 1),
            ("an order", |far| far.push(far[0])),
            ("an instance", |far| far[0] = 99),
        ];
        let mut document = document();
        document.instances[2].far = true;
        for (case, tamper) in cases {
            let mut tampered = cook(&document);
            tamper(&mut tampered.presentation.far);
            let bytes = tampered.to_cooked().expect("writes");
            let error = Zone::read(&bytes).expect_err(case).to_string();
            assert!(error.contains("far"), "{case}: {error}");
        }
    }

    #[test]
    fn a_cooked_zone_reads_back_in_place() {
        let bytes = zone().to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");

        let spawner = read.simulation.spawner(Name::new("player_start")).expect("there");
        assert_eq!(spawner.position(), [0.1, 0.0, 3.3]);
        assert_eq!(spawner.yaw(), 180f32.to_radians());
        assert_eq!(spawner.spawns.as_str(), "player");
        assert!(read.simulation.spawner(Name::new("nobody")).is_none());
        let trigger = read.simulation.trigger(Name::new("gate")).expect("there");
        assert_eq!(trigger.event.as_str(), "gate_entered");
        assert!(trigger.volume.holds([2.9, -1.9, 0.9]) && !trigger.volume.holds([3.1, 0.0, 0.0]));
        let well = read.simulation.trigger(Name::new("well")).expect("there");
        assert!(well.volume.holds([0.0, 2.4, 0.0]) && !well.volume.holds([2.0, 2.0, 0.0]));
        let steps = read.simulation.checkpoint(Name::new("gate_steps")).expect("there");
        assert_eq!(steps.position(), [3.2, 0.0, -14.0]);
        assert_eq!(steps.yaw(), 180f32.to_radians());
        assert!(steps.volume.holds([0.0, 1.9, 0.0]) && !steps.volume.holds([0.0, 2.1, 0.0]));
        assert!(
            read.simulation.checkpoint(Name::new("gate")).is_none(),
            "a trigger's name isn't a checkpoint's"
        );

        let presentation = &read.presentation;
        assert_eq!(presentation.day.as_ref().map(|day| day.as_str()), Some("a day's text"));
        let backdrop = presentation.backdrop.as_ref().expect("there");
        assert_eq!(backdrop.mesh.as_ref().copied(), Some(BACKDROP_MESH));
        assert_eq!(backdrop.instances(), 0..1);
        let cell = presentation.cell_at(CellCoord { x: 1, z: -1 }).expect("there");
        assert_eq!(cell.contents.mesh.as_ref().copied(), Some(CELL_MESH));
        assert_eq!(cell.contents.lights().len(), 1);
        assert_eq!(presentation.instances[cell.contents.instances().start].position(), [40.0, 0.0, -9.0]);
        assert_eq!(cell.contents.bounds().min[0], 32.0, "a light's reach counts");
        // A cell with an instance and a light and no mesh of its own.
        let other = presentation.cell_at(CellCoord { x: -1, z: 2 }).expect("there");
        assert!(other.contents.mesh.is_none());
        assert_eq!(other.contents.instances().len(), 1);
        assert!(presentation.cell_at(CellCoord { x: 0, z: 0 }).is_none());
        assert!(matches!(presentation.lights[0].shape(), CookedLightShape::Spot { .. }));
        assert_eq!(presentation.splines[0].point(1), [3.2, 2.5, -40.0]);
        assert_eq!(presentation.sky.as_ref().copied(), Some(SKY));
        assert_eq!(presentation.reflections.as_ref().copied(), Some(REFLECTIONS));
        let wind = presentation.wind.as_ref().expect("there").to_native();
        assert_eq!(wind, ZoneWind { direction: [1.0, 0.0, 0.0], strength: 0.5, gustiness: 0.2 });
        let weather = presentation.weather.as_ref().expect("there").to_native();
        assert_eq!(weather, ZoneWeather { wetness: 0.6, puddles: 0.3 });
        let fog = presentation.fog.as_ref().expect("there").to_native();
        assert_eq!(fog, ZoneFog { density: 1.5, height_base: Some(-0.5) });
    }

    #[test]
    fn loading_a_zone_holds_what_the_simulation_reads_and_only_names_the_rest() {
        let bytes = zone().to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        assert_eq!(read.references(), [COLLIDERS, NAVIGATION]);
        let mut expected = vec![MESH, CELL_MESH, BACKDROP_MESH, PROBES, REFLECTIONS, SKY];
        expected.sort_unstable();
        assert_eq!(read.presentation_references(), expected);
    }

    /// Whatever wrote these, `read` must refuse them: a pack's bytes needn't come from our cooker.
    #[test]
    fn cooked_data_the_document_would_refuse_is_refused() {
        type Tamper = fn(&mut Zone);
        let cases: [(&str, &str, Tamper); 32] = [
            ("cell size", "cell_size", |z| z.presentation.cell_size = 0.0),
            ("spawner order", "out of order", |z| z.simulation.spawners.reverse()),
            ("spawner id", "isn't its name's hash", |z| z.simulation.spawners[0].id ^= 1),
            ("spawner name", "empty", |z| z.simulation.spawners[0].name.clear()),
            ("spawner position", "finite", |z| z.simulation.spawners[1].position[0] = f32::NAN),
            ("spawner yaw", "finite", |z| z.simulation.spawners[1].yaw_degrees = f32::INFINITY),
            ("patrol's id", "isn't its name's hash", |z| z.simulation.patrols[0].id ^= 1),
            ("patrol's points", "finite", |z| z.simulation.patrols[0].points[1][2] = f32::NAN),
            ("spawner's patrol", "doesn't hold", |z| z.simulation.spawners[0].patrol = Some(3)),
            ("trigger order", "out of order", |z| z.simulation.triggers.reverse()),
            ("trigger volume", "extents", |z| {
                z.simulation.triggers[0].volume = CookedVolume::Box { half_extents: [0.0; 3] };
            }),
            ("trigger radius", "radius", |z| {
                z.simulation.triggers[0].volume = CookedVolume::Sphere { radius: f32::NAN };
            }),
            ("trigger event", "empty", |z| z.simulation.triggers[0].event.clear()),
            ("checkpoint order", "out of order", |z| z.simulation.checkpoints.reverse()),
            ("checkpoint id", "isn't its name's hash", |z| z.simulation.checkpoints[0].id ^= 1),
            ("checkpoint yaw", "finite", |z| z.simulation.checkpoints[1].yaw_degrees = f32::NAN),
            ("checkpoint volume", "radius", |z| {
                let gate =
                    z.simulation.checkpoints.iter_mut().find(|c| c.name == "gate_steps").expect("there");
                gate.volume = CookedVolume::Sphere { radius: 0.0 };
            }),
            ("encounters", "out of order", |z| z.simulation.encounters = vec![MESH, MESH]),
            ("cell order", "out of order", |z| z.presentation.cells[1].coord = z.presentation.cells[0].coord),
            ("bounds", "aren't a box", |z| z.presentation.cells[0].contents.bounds_min = [f32::NAN; 3]),
            ("bounds order", "aren't a box", |z| z.presentation.cells[0].contents.bounds_min[1] = 1e3),
            ("far bounds", "more than a cell", |z| z.presentation.cells[0].contents.bounds_max[0] = 9000.0),
            ("instance range", "ranges", |z| z.presentation.cells[0].contents.first_instance = 9),
            ("instance count", "places hold", |z| z.presentation.cells[1].contents.instance_count = 0),
            ("huge count", "ranges", |z| z.presentation.cells[0].contents.light_count = u32::MAX),
            ("instance turn", "unit length", |z| z.presentation.instances[0].rotation = [2.0, 0.0, 0.0, 0.0]),
            ("instance scale", "nonzero", |z| z.presentation.instances[0].scale = [0.0; 3]),
            ("light", "isn't positive", |z| z.presentation.lights[0].range = -1.0),
            ("spline", "points", |z| z.presentation.splines[0].points.clear()),
            ("wind", "horizontal", |z| {
                z.presentation.wind.as_mut().expect("there").direction = [0.0, 1.0, 0.0]
            }),
            ("weather", "wetness", |z| z.presentation.weather.as_mut().expect("there").wetness = 2.0),
            ("fog", "density", |z| z.presentation.fog.as_mut().expect("there").density = f32::NAN),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = zone();
            tamper(&mut tampered);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains(expected), "{what}: `{message}` must say `{expected}`");
        }
    }

    /// An instance filed under a cell it doesn't stand in would stream at the wrong time.
    #[test]
    fn a_cell_holding_another_cells_instance_is_refused() {
        let mut tampered = zone();
        let instances = &mut tampered.presentation.instances;
        let (first, last) = (instances[1].position, instances[2].position);
        (instances[1].position, instances[2].position) = (last, first);
        let bytes = tampered.to_cooked().expect("write");
        let message = Zone::read(&bytes).expect_err("swapped").to_string();
        assert!(message.contains("another cell"), "{message}");
    }

    #[test]
    fn another_types_bytes_and_a_stale_version_are_refused() {
        #[derive(Clone, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
        #[type_path = "sapphire::zone"]
        struct Other {
            value: u32,
        }
        impl Versioned for Other {
            const VERSION: u32 = 1;
        }
        let other = sapphire_serialize::to_cooked(&Other { value: 7 }).expect("write");
        assert!(Zone::read(&other).is_err());

        let bytes = zone().to_cooked().expect("write");
        assert!(Zone::read(&bytes[..16]).is_err());
        assert!(Zone::read(&[]).is_err());
    }

    /// A small xorshift, so a failure repeats.
    struct Random(u64);

    impl Random {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, limit: usize) -> usize {
            (self.next() % limit as u64) as usize
        }
    }

    /// Reads what's been let through: every accessor the runtime would use, so a value `validate` should
    /// have refused panics here. The reader's whole bargain is that this can't.
    fn use_all_of(zone: &ArchivedZone) {
        let mut seen = zone.references().len() + zone.presentation_references().len();
        let presentation = &zone.presentation;
        let contents = presentation
            .backdrop
            .as_ref()
            .into_iter()
            .chain(presentation.cells.iter().map(|cell| &cell.contents));
        for contents in contents {
            seen += presentation.instances[contents.instances()].len();
            seen += presentation.lights[contents.lights()].len();
        }
        for spline in presentation.splines.iter() {
            assert!(spline.point(spline.points.len() - 1)[0].is_finite());
        }
        for cell in presentation.cells.iter() {
            assert!(presentation.cell_at(cell.coord()).is_some(), "cells search by coordinate");
        }
        for spawner in zone.simulation.spawners.iter() {
            assert!(zone.simulation.spawner(Name::from_u64(spawner.id.to_native())).is_some());
        }
        for trigger in zone.simulation.triggers.iter() {
            assert!(zone.simulation.trigger(Name::from_u64(trigger.id.to_native())).is_some());
        }
        for spawner in zone.simulation.spawners.iter() {
            if let Some(patrol) = spawner.patrol() {
                assert!(zone.simulation.patrol(patrol).is_some_and(|walk| walk.points().count() > 1));
            }
        }
        let volumes = WaterVolumes::new(&zone.simulation, |_, from_y: f32, _, _| Some(from_y - 1.0));
        for x in [-20.0, 0.0, 21.0, 22.0, 9000.0] {
            for z in [-40.0, -27.0, -30.0, 0.0] {
                if let Some(sample) = volumes.at(x, -1.0, z) {
                    assert!(volumes.body(sample.body).is_some() && sample.surface_y.is_finite());
                    seen += 1;
                }
            }
        }
        let colliders = colliders();
        let digest = zone.simulation_digest(|_| Some(&colliders[..]));
        assert!(digest.is_ok(), "{digest:?}");
        std::hint::black_box(seen);
    }

    /// A fuzz in small: bit flips, byte changes and cuts of a good archive, in the header and the
    /// payload. Each must be refused or read as safely as a good one, and never panic. The fixed seed
    /// repeats a failure. 40,000 flips at about a thousand bytes covers each bit several times over.
    #[test]
    fn damaged_bytes_are_refused_or_safe_and_never_panic() {
        let good = water_zone().to_cooked().expect("write");
        let mut random = Random(0x5a17_e0ff_1ce5_d00d);
        let mut still_read = 0;
        for round in 0..40_000 {
            let mut damaged = good.clone();
            match round % 4 {
                0 => {
                    let at = random.below(damaged.len());
                    damaged[at] ^= 1 << random.below(8);
                }
                1 => {
                    let at = random.below(damaged.len());
                    damaged[at] = random.next() as u8;
                }
                2 => {
                    // A word of all ones or zeroes, as a length or an offset might become.
                    let at = random.below(damaged.len() - 4);
                    let word = if random.next() & 1 == 0 { [0xff; 4] } else { [0; 4] };
                    damaged[at..at + 4].copy_from_slice(&word);
                }
                _ => {
                    damaged = AlignedVec::new();
                    damaged.extend_from_slice(&good[..random.below(good.len())]);
                }
            }
            if let Ok(zone) = Zone::read(&damaged) {
                still_read += 1;
                use_all_of(zone);
            }
        }
        // Some flips land in values that were never checked to be anything else (a mesh's ID).
        assert!(still_read > 0, "the test damaged nothing it could still read");
    }

    /// A digest is of what the simulation reads, and of nothing else.
    #[test]
    fn the_digest_follows_what_the_simulation_reads() {
        let digest_of = |zone: &Zone, colliders: &[u8]| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(colliders)).expect("digests")
        };
        let colliders = colliders();
        let base = digest_of(&zone(), &colliders);

        type Tamper = fn(&mut Zone);
        let simulation: [(&str, Tamper); 13] = [
            ("a spawner's place", |z| z.simulation.spawners[0].position[1] += 0.25),
            ("a spawner's yaw", |z| z.simulation.spawners[0].yaw_degrees += 1.0),
            ("what spawns", |z| z.simulation.spawners[0].spawns.push('x')),
            ("who walks", |z| {
                let walker = z.simulation.spawners.iter_mut().find(|spawner| spawner.patrol.is_some());
                walker.expect("someone").patrol = None;
            }),
            ("a patrol's point", |z| z.simulation.patrols[0].points[0][0] += 0.25),
            ("whether it's closed", |z| z.simulation.patrols[0].closed ^= true),
            ("a trigger's place", |z| z.simulation.triggers[1].position[2] += 0.25),
            ("a trigger's volume", |z| {
                z.simulation.triggers[1].volume = CookedVolume::Sphere { radius: 0.25 }
            }),
            ("a trigger's event", |z| z.simulation.triggers[1].event.push('x')),
            ("a checkpoint's place", |z| z.simulation.checkpoints[0].position[0] += 0.25),
            ("a checkpoint's yaw", |z| z.simulation.checkpoints[0].yaw_degrees += 1.0),
            ("a checkpoint's volume", |z| {
                z.simulation.checkpoints[1].volume = CookedVolume::Sphere { radius: 0.25 }
            }),
            ("no colliders", |z| z.simulation.colliders = None),
        ];
        for (what, tamper) in simulation {
            let mut moved = zone();
            tamper(&mut moved);
            assert_ne!(digest_of(&moved, &colliders), base, "{what}");
        }
        let presentation: [(&str, Tamper); 9] = [
            ("a cell's bounds", |z| z.presentation.cells[0].contents.bounds_max[1] += 1.0),
            ("the reflections", |z| z.presentation.reflections = None),
            ("a light", |z| z.presentation.lights[0].intensity += 1.0),
            ("the day", |z| z.presentation.day = None),
            ("a rail", |z| z.presentation.splines[0].points[0][0] += 1.0),
            ("the sky", |z| z.presentation.sky = None),
            ("the wind", |z| z.presentation.wind = None),
            ("the weather", |z| z.presentation.weather = None),
            ("the fog", |z| z.presentation.fog = None),
        ];
        for (what, tamper) in presentation {
            let mut moved = zone();
            tamper(&mut moved);
            assert_eq!(digest_of(&moved, &colliders), base, "{what}");
        }

        let mut saved = colliders.to_vec();
        saved[colliders.len() - 1] ^= 1;
        assert_ne!(digest_of(&zone(), &saved), base, "the colliders' bytes are in it");
    }

    /// An exit names a zone without leaning on it: nothing of it loads with this one or ships with it. A
    /// replay does care where it leads, and doesn't care how soon the pack comes in.
    #[test]
    fn an_exit_is_no_reference_and_its_way_is_in_the_digest() {
        let mut cooked = zone();
        let bytes = cooked.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        assert!(!read.references().contains(&OTHER_ZONE));
        assert!(!read.presentation_references().contains(&OTHER_ZONE));
        assert_eq!(cooked.simulation.exits.len(), 2);
        assert!(cooked.simulation.exits.is_sorted_by_key(|exit| exit.id));
        let id = Name::new("to_market").as_u64();
        let at = cooked.simulation.exits.iter().position(|exit| exit.id == id).expect("cooked");
        assert_eq!(cooked.simulation.exits[at].pack, "zone_market");
        assert_eq!(cooked.simulation.exits[at].arrive, Name::new("from_town").as_u64());
        assert!(cooked.simulation.exits[at].prefetch);

        let colliders = colliders();
        let digest = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let before = digest(&cooked);
        cooked.simulation.exits[at].prefetch = false;
        assert_eq!(digest(&cooked), before, "how soon a pack loads is nobody's business but the frame's");
        cooked.simulation.exits[at].arrive = Name::new("elsewhere").as_u64();
        assert_ne!(digest(&cooked), before, "where it arrives is");
    }

    #[test]
    fn a_digest_says_what_it_lacks() {
        let bytes = zone().to_cooked().expect("write");
        let error = Zone::read(&bytes).expect("read").simulation_digest(|_| None).unwrap_err();
        assert!(
            matches!(error, ZoneError::NotLoaded { what: "collider set", id } if id == COLLIDERS),
            "{error}"
        );
    }

    /// A pack an exit names has to be one a mount can ask for.
    #[test]
    fn a_bad_pack_name_in_an_exit_is_refused_on_read() {
        let mut bad = zone();
        bad.simulation.exits[0].pack = String::new();
        let error = Zone::read(&bad.to_cooked().expect("write")).expect_err("refused").to_string();
        assert!(error.contains("exit `"), "{error}");
    }

    /// The test CI's Linux, Windows and macOS jobs read, on x86-64 and arm64. The digest goes through
    /// the process's stderr, past the test harness's capture, so a passing job's log shows it, and it's
    /// pinned, so a different one fails the job with the number. Search a job's log for
    /// `sapphire_zone digest`. The value moves when `ZoneSimulation::VERSION`, the text below or the collider
    /// cook's output changes: set it to what this prints.
    #[test]
    fn digest_pins() {
        use std::io::Write as _;

        let colliders = colliders();
        let bytes = zone().to_cooked().expect("write");
        let digest =
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests");
        let colliders_hash = xxhash_rust::xxh3::xxh3_64(&colliders);
        let line = format!(
            "sapphire_zone digest {digest:#018x} colliders {colliders_hash:#018x} on {}\n",
            std::env::consts::ARCH
        );
        std::io::stderr().write_all(line.as_bytes()).expect("stderr takes it");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "the digest moved; {line}");
    }

    /// [`digest_pins`] for a zone with water, which only such a zone's digest writes: the moat, the brook and
    /// the sea move it from the same zone's without, and it's pinned the same way (`sapphire_zone water
    /// digest` in a job's log). It moves when the water section's text or order changes.
    #[test]
    fn water_moves_the_digest_and_is_pinned() {
        use std::io::Write as _;

        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let digest = digest_of(&water_zone());
        assert_ne!(digest, digest_of(&zone()), "water is in the digest");
        let line = format!("sapphire_zone water digest {digest:#018x} on {}\n", std::env::consts::ARCH);
        std::io::stderr().write_all(line.as_bytes()).expect("stderr takes it");
        assert_eq!(digest, 0x131b_a8cb_4d77_d2af, "the water digest moved; {line}");
    }

    /// Every value the query reads is in the digest, and nothing it doesn't: a body's material, probe and
    /// shore margin are drawing's.
    #[test]
    fn the_digest_follows_what_the_query_reads() {
        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let base = digest_of(&water_zone());
        let at = |zone: &Zone, name: &str| {
            zone.simulation.water.iter().position(|body| body.name == name).expect("there")
        };
        type Tamper = fn(&mut Zone, usize, usize, usize);
        let simulation: [(&str, Tamper); 9] = [
            ("a lake's point", |z, moat, _, _| {
                let WaterShape::Lake { outline, .. } = &mut z.simulation.water[moat].shape else {
                    unreachable!()
                };
                outline[2][1] += 0.25;
            }),
            ("a lake's height", |z, moat, _, _| {
                let WaterShape::Lake { height, .. } = &mut z.simulation.water[moat].shape else {
                    unreachable!()
                };
                *height += 0.25;
            }),
            ("a river's point", |z, _, brook, _| {
                let WaterShape::River { points } = &mut z.simulation.water[brook].shape else {
                    unreachable!()
                };
                points[1].at[1] += 0.25;
            }),
            ("a river's width", |z, _, brook, _| {
                let WaterShape::River { points } = &mut z.simulation.water[brook].shape else {
                    unreachable!()
                };
                points[0].width += 0.25;
            }),
            ("a river's speed", |z, _, brook, _| {
                let WaterShape::River { points } = &mut z.simulation.water[brook].shape else {
                    unreachable!()
                };
                points[0].speed += 0.25;
            }),
            ("the sea's height", |z, _, _, sea| {
                z.simulation.water[sea].shape = WaterShape::Ocean { height: -2.0 }
            }),
            ("a frozen surface", |z, moat, _, _| z.simulation.water[moat].surface = WaterSurface::Frozen),
            ("whether it swims", |z, _, brook, _| z.simulation.water[brook].swim = true),
            ("a body fewer", |z, _, brook, _| {
                z.simulation.water.remove(brook);
                z.presentation.water.remove(brook);
            }),
        ];
        let zone = water_zone();
        let (moat, brook, sea) = (at(&zone, "moat"), at(&zone, "brook"), at(&zone, "sea"));
        for (what, tamper) in simulation {
            let mut moved = water_zone();
            tamper(&mut moved, moat, brook, sea);
            if let Some(body) = moved.simulation.water.get_mut(moat) {
                (body.bounds_min, body.bounds_max) = body.shape.bounds();
            }
            if let Some(body) = moved.simulation.water.get_mut(brook) {
                (body.bounds_min, body.bounds_max) = body.shape.bounds();
            }
            assert_ne!(digest_of(&moved), base, "{what}");
        }
        let presentation: [(&str, Tamper); 3] = [
            ("a material", |z, moat, _, _| z.presentation.water[moat].material = None),
            ("a probe", |z, moat, _, _| z.presentation.water[moat].probe = None),
            ("a shore margin", |z, _, _, sea| z.presentation.water[sea].shore_margin = 0.5),
        ];
        for (what, tamper) in presentation {
            let mut moved = water_zone();
            tamper(&mut moved, moat, brook, sea);
            assert_eq!(digest_of(&moved), base, "{what}");
        }
    }

    /// Water reads back in place: the query answers over the archive, and drawing finds each body's surface
    /// and its material among what the zone names.
    #[test]
    fn a_cooked_zones_water_reads_back() {
        let bytes = water_zone().to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        assert!(read.presentation_references().contains(&WATER_MATERIAL));
        assert!(!read.references().contains(&WATER_MATERIAL), "drawing's, never the simulation's");
        let volumes = WaterVolumes::new(&read.simulation, |_, from_y: f32, _, _| Some(from_y - 2.0));
        let moat = volumes.at(0.0, -1.0, -27.0).expect("the moat");
        assert_eq!((moat.kind, moat.surface_y, moat.depth), (WaterKind::Lake, -0.5, Some(2.0)));
        let surface = &read.presentation.water[usize::from(moat.body)];
        assert_eq!(surface.id, read.simulation.water[usize::from(moat.body)].id);
        assert_eq!(
            (surface.probe.as_ref().map(|probe| probe.to_native()), surface.shore_margin.to_native()),
            (Some(0), 2.0)
        );
        let brook = volumes.at(22.0, 0.0, -30.0).expect("the brook");
        assert_eq!((brook.kind, brook.swim), (WaterKind::River, false));
        assert_eq!(volumes.at(0.0, -4.0, 0.0).expect("the sea").kind, WaterKind::Ocean);
        assert_eq!(volumes.at(0.0, -2.0, 0.0), None, "over the sea, off the moat");
    }

    /// Whatever wrote these, `read` must refuse water the document would: a pack's bytes needn't come from our
    /// cooker, and the query trusts a body's bounds.
    #[test]
    fn cooked_water_the_document_would_refuse_is_refused() {
        type Tamper = fn(&mut Zone);
        let cases: [(&str, &str, Tamper); 12] = [
            ("order", "out of order", |z| z.simulation.water.reverse()),
            ("id", "isn't its name's hash", |z| z.simulation.water[0].id ^= 1),
            ("bounds", "aren't its shape's", |z| z.simulation.water[0].bounds_max[0] += 1.0),
            ("two seas", "one sea", |z| {
                let lake = z.simulation.water.iter_mut().find(|body| body.name == "moat").expect("there");
                lake.shape = WaterShape::Ocean { height: 0.0 };
                (lake.bounds_min, lake.bounds_max) = lake.shape.bounds();
            }),
            ("an outline", "cross or touch", |z| {
                let lake = z.simulation.water.iter_mut().find(|body| body.name == "moat").expect("there");
                let WaterShape::Lake { outline, .. } = &mut lake.shape else { unreachable!() };
                outline.swap(0, 1);
            }),
            ("a river", "width", |z| {
                let brook = z.simulation.water.iter_mut().find(|body| body.name == "brook").expect("there");
                let WaterShape::River { points } = &mut brook.shape else { unreachable!() };
                points[0].width = f32::NAN;
            }),
            ("surfaces", "surfaces for", |z| {
                z.presentation.water.pop();
            }),
            ("a surface's body", "another body's", |z| z.presentation.water.swap(0, 1)),
            ("a margin", "from 0 to", |z| z.presentation.water[0].shore_margin = f32::INFINITY),
            ("a probe", "has none", |z| {
                z.presentation.reflections = None;
                z.presentation.water.iter_mut().for_each(|surface| surface.probe = Some(0));
            }),
            ("a probe's place", "probe 4294967295, past the 42", |z| {
                z.presentation.water[0].probe = Some(u32::MAX)
            }),
            ("the place past the last", "probe 42, past", |z| z.presentation.water[0].probe = Some(42)),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = water_zone();
            tamper(&mut tampered);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains(expected), "{what}: `{message}` must say `{expected}`");
        }
        let mut crowded = water_zone();
        let body = crowded.simulation.water[0].clone();
        crowded.simulation.water = (0..=MAX_BODIES)
            .map(|index| {
                let name = format!("pool_{index}");
                CookedWaterVolume { id: Name::new(&name).as_u64(), name, ..body.clone() }
            })
            .collect();
        crowded.simulation.water.sort_unstable_by_key(|body| body.id);
        let message = Zone::read(&crowded.to_cooked().expect("write")).expect_err("17").to_string();
        assert!(message.contains("more than the 16"), "{message}");
    }

    /// Version 8 bytes, as M5 cooked them, read for one release (cooker rule 2): `read` refuses them as stale,
    /// and `upgrade` makes them this version's, a zone with no water whose digest is the one it had.
    #[test]
    fn a_version_8_zone_reads_as_one_with_no_water() {
        let current = zone();
        let old = v8::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 8") && message.contains("recook"), "{message}");

        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 8 bytes are rewritten");
        let bytes = current.to_cooked().expect("write");
        assert_eq!(upgraded.as_slice(), bytes.as_slice(), "the very bytes a cook writes today");
        assert!(Zone::upgrade(&bytes).expect("reads").is_none(), "today's bytes are left as they are");

        // Water dropped on the way to version 8 comes back as none, and the digest is the zone's without it.
        let colliders = colliders();
        let from_water = Zone::upgrade(&v8::write(&water_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&from_water).expect("read");
        assert!(read.simulation.water.is_empty() && read.presentation.water.is_empty());
        assert_eq!(
            read.simulation_digest(|_| Some(&colliders[..])).expect("digests"),
            0x15dc_b5da_8e03_1351,
            "digest_pins's"
        );
    }

    /// [`zone`] with rooms (M6 U5): the street outdoors and a gatehouse over it.
    fn room_zone() -> Zone {
        let mut document = document();
        document.rooms = vec![
            ZoneRoom {
                name: "street".to_owned(),
                position: [0.0, 6.0, 0.0],
                volume: Volume::Box { half_extents: [60.0, 6.0, 60.0] },
                reverb: "street".to_owned(),
                priority: 0,
                outdoor: true,
                fade: 0.5,
            },
            ZoneRoom {
                name: "gatehouse".to_owned(),
                position: [3.2, 2.0, -20.0],
                volume: Volume::Sphere { radius: 4.0 },
                reverb: "shelter".to_owned(),
                priority: 2,
                outdoor: false,
                fade: 0.4,
            },
        ];
        cook(&document)
    }

    /// Rooms are presentation: they read back by ascending ID as written, and the digest is [`digest_pins`']
    /// for the same zone without them.
    #[test]
    fn rooms_read_back_and_leave_the_digest_alone() {
        let colliders = colliders();
        let zone = room_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let rooms: Vec<_> = read.presentation.rooms.iter().map(|room| room.name.as_str()).collect();
        let mut expected = ["street", "gatehouse"];
        expected.sort_unstable_by_key(|name| Name::new(name).as_u64());
        assert_eq!(rooms, expected);
        let gatehouse =
            read.presentation.rooms.iter().find(|room| room.name == "gatehouse").expect("it's there");
        assert_eq!(gatehouse.position(), [3.2, 2.0, -20.0]);
        assert_eq!(gatehouse.volume.to_native(), CookedVolume::Sphere { radius: 4.0 });
        assert_eq!(
            (gatehouse.reverb.as_str(), gatehouse.priority, gatehouse.outdoor, gatehouse.fade.to_native()),
            ("shelter", 2, false, 0.4)
        );
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: rooms aren't the simulation's");
        assert_eq!(zone.simulation, self::zone().simulation);
    }

    #[test]
    fn cooked_rooms_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut Zone);
        let cases: [(&str, &str, Tamper); 5] = [
            ("an order", "out of order", |z| z.presentation.rooms.swap(0, 1)),
            ("an ID", "name's hash", |z| z.presentation.rooms[0].id ^= 1),
            ("a fade", "from 0 to", |z| z.presentation.rooms[0].fade = 12.0),
            ("a reverb", "empty", |z| z.presentation.rooms[0].reverb.clear()),
            ("a volume", "half extents", |z| {
                z.presentation
                    .rooms
                    .iter_mut()
                    .for_each(|room| room.volume = CookedVolume::Box { half_extents: [0.0; 3] });
            }),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = room_zone();
            tamper(&mut tampered);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains(expected), "{what}: `{message}` must say `{expected}`");
        }
        let mut crowded = room_zone();
        let room = crowded.presentation.rooms[0].clone();
        crowded.presentation.rooms = (0..=MAX_ROOMS)
            .map(|index| {
                let name = format!("room_{index}");
                CookedRoom { id: Name::new(&name).as_u64(), name, ..room.clone() }
            })
            .collect();
        crowded.presentation.rooms.sort_unstable_by_key(|room| room.id);
        let message = Zone::read(&crowded.to_cooked().expect("write")).expect_err("257").to_string();
        assert!(message.contains("more than the 256"), "{message}");
    }

    /// Version 9 bytes, as M6 W2 cooked them, read for one release (cooker rule 2): `read` refuses them as stale,
    /// and `upgrade` makes them this version's, a zone with no rooms whose digest is the one it had.
    #[test]
    fn a_version_9_zone_upgrades_to_one_without_rooms() {
        let current = zone();
        let old = v9::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 9") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 9 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");

        let colliders = colliders();
        let from_rooms = Zone::upgrade(&v9::write(&room_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&from_rooms).expect("read");
        assert!(read.presentation.rooms.is_empty());
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's");
        let water = Zone::upgrade(&v9::write(&water_zone())).expect("reads").expect("rewritten");
        assert_eq!(Zone::read(&water).expect("read").presentation.water.len(), 3, "water comes through");
    }

    /// A zone with a weather plan: two slots and two regions, over the shared document's text.
    fn weather_zone() -> Zone {
        let mut document = document();
        let choice = |state: &str, weight: u32| WeatherChoice { state: state.to_owned(), weight };
        document.weather_plan = Some(ZoneWeatherPlan {
            states: "presets.weather.ron".to_owned(),
            seed: 7,
            schedule: vec![
                WeatherSlot { from: 6.0, states: vec![choice("clear", 3), choice("rain", 1)] },
                WeatherSlot { from: 20.0, states: vec![choice("mist", 1)] },
            ],
            regions: vec![
                WeatherRegion {
                    name: "summit".to_owned(),
                    position: [0.0, 80.0, -120.0],
                    shape: ZoneShape::Ellipsoid { radii: [60.0, 30.0, 40.0], yaw: 20.0 },
                    state: "snow".to_owned(),
                    priority: 1,
                },
                WeatherRegion {
                    name: "basin".to_owned(),
                    position: [200.0, 0.0, 0.0],
                    shape: ZoneShape::Box { half_extents: [50.0, 20.0, 30.0], yaw: -35.0 },
                    state: "sandstorm".to_owned(),
                    priority: 0,
                },
            ],
            overrides: vec![WeatherOverride {
                flag: "bridge_burned".to_owned(),
                state: "storm".to_owned(),
                seconds: Some(45.0),
            }],
        });
        let geometry = |weather| ZoneGeometry { weather, ..geometry() };
        assert!(document.cook(geometry(None)).is_err(), "a plan needs its states' text");
        document.cook(geometry(Some("(states text)".to_owned()))).expect("cooks")
    }

    /// A weather plan is presentation: it reads back as written, its regions by ascending ID, and the digest is
    /// [`digest_pins`'] for the same zone without it.
    #[test]
    fn a_weather_plan_reads_back_and_leaves_the_digest_alone() {
        let zone = weather_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let plan = read.presentation.weather_plan.as_ref().expect("there");
        assert_eq!((plan.states.as_str(), plan.seed.to_native()), ("(states text)", 7));
        let slots: Vec<WeatherSlot> = plan.schedule.iter().map(ArchivedWeatherSlot::to_native).collect();
        assert_eq!(slots, zone.presentation.weather_plan.as_ref().expect("there").schedule);
        let mut expected = ["summit", "basin"];
        expected.sort_unstable_by_key(|name| Name::new(name).as_u64());
        let regions: Vec<_> = plan.regions.iter().map(|region| region.name.as_str()).collect();
        assert_eq!(regions, expected);
        let summit = plan.regions.iter().find(|region| region.name == "summit").expect("there");
        assert_eq!(summit.shape.to_native(), ZoneShape::Ellipsoid { radii: [60.0, 30.0, 40.0], yaw: 20.0 });
        assert_eq!(
            (summit.position(), summit.state.as_str(), summit.priority),
            ([0.0, 80.0, -120.0], "snow", 1)
        );
        let overrides: Vec<WeatherOverride> = plan.overrides.iter().map(|beat| beat.to_native()).collect();
        assert_eq!(
            overrides,
            zone.presentation.weather_plan.as_ref().expect("there").overrides,
            "as written"
        );
        assert_eq!(plan.to_native(), *zone.presentation.weather_plan.as_ref().expect("there"));
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: weather isn't the simulation's");
    }

    #[test]
    fn a_cooked_plan_the_document_would_refuse_is_refused() {
        type Tamper = fn(&mut CookedWeatherPlan);
        let cases: [(&str, &str, Tamper); 7] = [
            ("an order", "out of order", |plan| plan.regions.swap(0, 1)),
            ("a flag", "has an override already", |plan| plan.overrides.push(plan.overrides[0].clone())),
            ("an override's seconds", "0 or more", |plan| plan.overrides[0].seconds = Some(f32::NAN)),
            ("a shape", "extents", |plan| plan.regions[0].shape = ZoneShape::Sphere { radius: -1.0 }),
            ("a slot", "hours must rise", |plan| plan.schedule[1].from = 3.0),
            ("a weight", "weighs nothing", |plan| plan.schedule[0].states[0].weight = 0),
            ("no text", "empty", |plan| plan.states.clear()),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = weather_zone();
            tamper(tampered.presentation.weather_plan.as_mut().expect("there"));
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains(expected), "{what}: `{message}` must say `{expected}`");
        }
    }

    /// Version 10 bytes, as M6 U5 cooked them, read for one release (cooker rule 2): `read` refuses them as
    /// stale, and `upgrade` makes them this version's, a zone with no weather plan whose digest is the one it
    /// had.
    #[test]
    fn a_version_10_zone_upgrades_to_one_without_a_weather_plan() {
        let current = zone();
        let old = v10::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 10") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 10 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let from_plan = Zone::upgrade(&v10::write(&weather_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&from_plan).expect("read");
        assert!(read.presentation.weather_plan.is_none());
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's");
        let rooms = Zone::upgrade(&v10::write(&room_zone())).expect("reads").expect("rewritten");
        assert_eq!(Zone::read(&rooms).expect("read").presentation.rooms.len(), 2, "rooms come through");
        let water = Zone::upgrade(&v10::write(&water_zone())).expect("reads").expect("rewritten");
        assert_eq!(Zone::read(&water).expect("read").presentation.water.len(), 3, "water comes through");
    }

    const FOLIAGE: AssetId = AssetId::from_text("6c1d2e3f-4a5b-4c6d-8e7f-90a1b2c3d4e5");

    /// [`zone`] with foliage: two cells' scatter sets.
    fn foliage_zone() -> Zone {
        let mut document = document();
        document.foliage = Some(FOLIAGE);
        let cells = [[0, -1], [1, -1]]
            .map(|coord| CookedScatterCell { coord, scatter: FOLIAGE.sub_asset(&format!("{coord:?}")) });
        let foliage = CookedZoneFoliage { foliage: FOLIAGE, cells: cells.to_vec() };
        let geometry = |foliage| ZoneGeometry { foliage, ..geometry() };
        assert!(document.cook(geometry(None)).is_err(), "foliage needs its sets");
        document.cook(geometry(Some(foliage))).expect("cooks")
    }

    /// Foliage is presentation: its kinds and sets are named, never held, and the digest is [`digest_pins`'].
    #[test]
    fn foliage_is_named_and_leaves_the_digest_alone() {
        let zone = foliage_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let named = read.presentation_references();
        let foliage = zone.presentation.foliage.as_ref().expect("there");
        assert!(named.contains(&FOLIAGE) && foliage.cells.iter().all(|cell| named.contains(&cell.scatter)));
        assert!(!read.references().contains(&FOLIAGE), "loading the zone doesn't hold it");
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: foliage isn't the simulation's");

        let mut unordered = zone.clone();
        unordered.presentation.foliage.as_mut().expect("there").cells.swap(0, 1);
        let message = Zone::read(&unordered.to_cooked().expect("write")).expect_err("refused").to_string();
        assert!(message.contains("ascending cell"), "{message}");
    }

    /// A zone without colliders has nothing for its plants to stand on.
    #[test]
    fn foliage_needs_colliders() {
        let text = format!(
            r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 32.0), foliage: Some("{FOLIAGE}")))"#
        );
        let message = ZoneDocument::from_ron(&text).expect_err("refused").to_string();
        assert!(message.contains("`foliage`") && message.contains("colliders"), "{message}");
    }

    /// Version 11 bytes, as M6 W8a cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no foliage whose digest and bytes are those it had at this version.
    #[test]
    fn a_version_11_zone_upgrades_to_one_without_foliage() {
        // Version 11 had no story beats (M6 Y6): its plan comes through without them.
        let mut current = weather_zone();
        current.presentation.weather_plan.as_mut().expect("a plan").overrides.clear();
        let old = v11::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 11") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 11 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let dropped = Zone::upgrade(&v11::write(&foliage_zone())).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.foliage.is_none());
        let water = Zone::upgrade(&v11::write(&water_zone())).expect("reads").expect("rewritten");
        assert_eq!(Zone::read(&water).expect("read").presentation.water.len(), 3, "water comes through");
    }

    /// [`zone`] with three atmosphere volumes (M6 V1), two of them naming one preset.
    fn atmosphere_zone() -> Zone {
        let mut document = document();
        let volume = |name: &str, shape, look: &str, priority| AtmosphereVolume {
            id: name.to_owned(),
            name: name.to_owned(),
            position: [4.0, 2.0, -12.0],
            shape,
            look: look.to_owned(),
            blend: 3.0,
            strength: 0.8,
            priority,
            ambience: None,
        };
        document.volumes = vec![
            volume("grotto", ZoneShape::Ellipsoid { radii: [8.0, 4.0, 6.0], yaw: 25.0 }, "cave_day.ron", 0),
            volume("inn", ZoneShape::Box { half_extents: [4.0, 2.0, 3.0], yaw: -10.0 }, "inn_day.ron", 2),
            volume("cellar", ZoneShape::Sphere { radius: 3.0 }, "cave_day.ron", 1),
        ];
        assert_eq!(document.volume_looks(), ["cave_day.ron", "inn_day.ron"]);
        let geometry = |volume_looks| ZoneGeometry { volume_looks, ..geometry() };
        assert!(document.cook(geometry(Vec::new())).is_err(), "volumes need their looks' text");
        document.cook(geometry(vec!["(cave text)".to_owned(), "(inn text)".to_owned()])).expect("cooks")
    }

    /// Atmosphere volumes are presentation: they read back as written, by ascending ID with their looks once each,
    /// name no asset, and the digest is [`digest_pins`'] for the same zone without them.
    #[test]
    fn atmosphere_volumes_read_back_and_leave_the_digest_alone() {
        let zone = atmosphere_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let atmosphere = read.presentation.atmosphere.to_native();
        assert_eq!(atmosphere, zone.presentation.atmosphere);
        assert_eq!(atmosphere.looks, ["(cave text)", "(inn text)"]);
        let mut expected = ["grotto", "inn", "cellar"];
        expected.sort_unstable_by_key(|name| Name::new(name).as_u64());
        let names: Vec<&str> = atmosphere.volumes.iter().map(|volume| volume.name.as_str()).collect();
        assert_eq!(names, expected);
        let inn = atmosphere.volumes.iter().find(|volume| volume.name == "inn").expect("there");
        assert_eq!(inn.shape, ZoneShape::Box { half_extents: [4.0, 2.0, 3.0], yaw: -10.0 });
        assert_eq!((inn.look, inn.priority, inn.blend, inn.strength), (1, 2, 3.0, 0.8));
        let orders: Vec<(&str, u32)> =
            atmosphere.volumes.iter().map(|volume| (volume.name.as_str(), volume.order)).collect();
        for (name, order) in [("grotto", 0), ("inn", 1), ("cellar", 2)] {
            assert!(orders.contains(&(name, order)), "each keeps its place in the document: {orders:?}");
        }
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: atmosphere isn't the simulation's");
        let plain = zone_bytes();
        let plain = Zone::read(&plain).expect("read");
        assert_eq!(read.presentation_references(), plain.presentation_references(), "volumes name no asset");
        assert_eq!(read.references(), plain.references());
    }

    fn zone_bytes() -> AlignedVec {
        zone().to_cooked().expect("write")
    }

    #[test]
    fn cooked_volumes_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut CookedAtmosphere);
        let cases: [(&str, &str, Tamper); 9] = [
            ("an order", "out of order", |atmosphere| atmosphere.volumes.swap(0, 1)),
            ("a shared place", "isn't a place of its own", |atmosphere| {
                atmosphere.volumes[1].order = atmosphere.volumes[0].order;
            }),
            ("a place past the list", "isn't a place of its own", |atmosphere| {
                atmosphere.volumes[0].order = 9
            }),
            ("a shape", "extents", |atmosphere| {
                atmosphere.volumes[0].shape = ZoneShape::Sphere { radius: 0.0 }
            }),
            ("a blend", "isn't from 0", |atmosphere| atmosphere.volumes[0].blend = -1.0),
            ("a strength", "isn't from 0 to 1", |atmosphere| atmosphere.volumes[0].strength = 2.0),
            ("a look", "isn't one of the zone's", |atmosphere| atmosphere.volumes[0].look = 2),
            ("no text", "empty", |atmosphere| atmosphere.looks[1].clear()),
            ("an unnamed look", "no volume names it", |atmosphere| {
                atmosphere.looks.push("(more)".to_owned())
            }),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = atmosphere_zone();
            tamper(&mut tampered.presentation.atmosphere);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains(expected), "{what}: `{message}` must say `{expected}`");
        }
    }

    /// Version 12 bytes, as M6 G1a cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no atmosphere volumes whose bytes are those it has at this version, its foliage kept.
    #[test]
    fn a_version_12_zone_upgrades_to_one_without_atmosphere_volumes() {
        let current = foliage_zone();
        let old = v12::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 12") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 12 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let dropped = Zone::upgrade(&v12::write(&atmosphere_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(
            read.presentation.atmosphere.volumes.is_empty() && read.presentation.atmosphere.looks.is_empty()
        );
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's");
        let water = Zone::upgrade(&v12::write(&water_zone())).expect("reads").expect("rewritten");
        assert_eq!(Zone::read(&water).expect("read").presentation.water.len(), 3, "water comes through");
    }

    const MOAT_MESH: AssetId = AssetId::from_text("1f2e3d4c-5b6a-4978-8a9b-0c1d2e3f4a5b");
    const BROOK_MESH: AssetId = AssetId::from_text("2a3b4c5d-6e7f-4809-9a1b-2c3d4e5f6a7b");

    /// [`water_zone`] with its moat's and brook's drawn meshes, as a cook names them (M6 W3a).
    fn drawn_water_zone() -> Zone {
        let mut zone = water_zone();
        for surface in &mut zone.presentation.water {
            let volume =
                zone.simulation.water.iter().find(|volume| volume.id == surface.id).expect("its body");
            surface.mesh = match volume.name.as_str() {
                "moat" => Some(MOAT_MESH),
                "brook" => Some(BROOK_MESH),
                _ => None,
            };
        }
        zone
    }

    /// A surface's mesh is presentation: named, never in the digest, and never the sea's; a cook gives each lake
    /// and river the mesh its geometry names, by the body's name.
    #[test]
    fn water_meshes_are_named_and_leave_the_digest_alone() {
        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let drawn = drawn_water_zone();
        assert_eq!(digest_of(&drawn), digest_of(&water_zone()), "a mesh isn't the simulation's");
        let bytes = drawn.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let named = read.presentation_references();
        assert!(named.contains(&MOAT_MESH) && named.contains(&BROOK_MESH), "{named:?}");
        assert!(!read.references().contains(&MOAT_MESH), "loading the zone doesn't hold it");

        let mut document = document();
        document.water = water_bodies();
        let meshes = [("moat", MOAT_MESH), ("brook", BROOK_MESH)].map(|(name, id)| (name.to_owned(), id));
        let cooked =
            document.cook(ZoneGeometry { water: meshes.clone().into(), ..geometry() }).expect("cooks");
        assert_eq!(cooked, drawn, "the cook names each body's mesh");
        let stray = ZoneGeometry { water: [("puddle".to_owned(), MOAT_MESH)].into(), ..geometry() };
        let message = document.cook(stray).expect_err("refused").to_string();
        assert!(message.contains("puddle"), "{message}");

        // The sea's names its coast's info texture (M6 H2), read as any other's.
        let coast = ZoneGeometry { water: [("sea".to_owned(), MOAT_MESH)].into(), ..geometry() };
        let cooked = document.cook(coast).expect("cooks");
        let index = cooked.simulation.water.iter().position(|volume| volume.name == "sea").expect("there");
        assert_eq!(cooked.presentation.water[index].mesh, Some(MOAT_MESH));
        let bytes = cooked.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        assert!(read.presentation_references().contains(&MOAT_MESH));
    }

    /// Version 13 bytes, as M6 V1 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone whose surfaces have no meshes and whose digest and bytes are those it had at this version,
    /// its atmosphere volumes and foliage kept.
    #[test]
    fn a_version_13_zone_upgrades_to_one_without_drawn_water() {
        let current = water_zone();
        let old = v13::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 13") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 13 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let dropped = Zone::upgrade(&v13::write(&drawn_water_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.water.iter().all(|surface| surface.mesh.is_none()));
        let atmosphere = atmosphere_zone();
        let kept = Zone::upgrade(&v13::write(&atmosphere)).expect("reads").expect("rewritten");
        let kept = Zone::read(&kept).expect("read").presentation.atmosphere.to_native();
        assert_eq!(kept, atmosphere.presentation.atmosphere, "atmosphere volumes come through");
        let foliage = Zone::upgrade(&v13::write(&foliage_zone())).expect("reads").expect("rewritten");
        assert!(Zone::read(&foliage).expect("read").presentation.foliage.is_some(), "foliage comes through");
    }

    /// The brook's reading as a cook gives it: its one stretch, no fall, and a rapids site halfway down.
    fn brook_reading() -> crate::water::CookedRiver {
        use crate::water::{CookedRiver, CookedStretch, WaterSite, WaterSiteKind};
        CookedRiver {
            stretches: vec![CookedStretch {
                way: [0.196_116_14, 0.980_580_7],
                speed: [1.0, 1.5],
                slope: 0.024_514_517,
                along: [0.0, 20.396_078],
                fall: false,
            }],
            falls: Vec::new(),
            sites: vec![WaterSite {
                kind: WaterSiteKind::Rapids,
                position: [22.0, 0.75, -30.0],
                strength: 0.5,
            }],
        }
    }

    /// A river's sites cook into the zone's placed effects (M6 H3b): each in its cell after the document's own, its
    /// kind's effect, looped, at its point and never in the backdrop, so the world's effects fire it as they do a
    /// placed one; and the digest is the zone's without them, with sites the document's effects and the zone's cap
    /// counted together.
    #[test]
    fn a_rivers_sites_cook_into_its_cells_placed_effects() {
        use crate::water::{FALL_FOOT_EFFECT, RAPIDS_EFFECT, WaterSite, WaterSiteKind};
        let mut document = document();
        document.water = water_bodies();
        let mut reading = brook_reading();
        reading.sites.push(WaterSite {
            kind: WaterSiteKind::FallFoot,
            position: [41.0, 0.5, -9.0],
            strength: 1.0,
        });
        let rivers: std::collections::BTreeMap<String, _> = [("brook".to_owned(), reading)].into();
        let zone = document.cook(ZoneGeometry { rivers: rivers.clone(), ..geometry() }).expect("cooks");
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("reads");
        let presentation = &read.presentation;
        let names = |cell: CellCoord| -> Vec<(&str, [f32; 3], bool)> {
            let index =
                presentation.cells.iter().position(|each| each.coord() == cell).expect("its cell") as u32;
            presentation.effects[presentation.effects_of(Some(index))]
                .iter()
                .map(|effect| (effect.effect.as_str(), effect.position(), effect.looped))
                .collect()
        };
        assert_eq!(names(CellCoord { x: 0, z: -1 }), [(RAPIDS_EFFECT, [22.0, 0.75, -30.0], true)]);
        assert_eq!(names(CellCoord { x: 1, z: -1 }), [(FALL_FOOT_EFFECT, [41.0, 0.5, -9.0], true)]);
        assert!(presentation.effects_of(None).is_empty(), "none in the backdrop");
        let without = document.cook(geometry()).expect("cooks");
        assert!(without.presentation.effects.is_empty());
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(
            digest(&bytes),
            digest(&without.to_cooked().expect("write")),
            "the digest it has without them"
        );
        let placed = crate::effects::EffectPlacement {
            id: "brazier".to_owned(),
            effect: "ember_drift".to_owned(),
            position: [41.0, 1.0, -8.0],
            ..crate::effects::EffectPlacement::default()
        };
        document.effects = (0..crate::effects::MAX_EFFECTS - 1)
            .map(|index| crate::effects::EffectPlacement { id: format!("e{index}"), ..placed.clone() })
            .collect();
        let error = document.cook(ZoneGeometry { rivers, ..geometry() }).expect_err("over the cap");
        assert!(error.to_string().contains("river sites"), "{error}");
    }

    /// [`water_zone`] with the brook's reading.
    fn river_zone() -> Zone {
        let mut zone = water_zone();
        let brook = zone.simulation.water.iter().position(|volume| volume.name == "brook").expect("there");
        zone.presentation.water[brook].river = Some(brook_reading());
        zone
    }

    /// A river comes to rest before its mouth only where it ends in a lake (M6 H3b), measured to where it enters it:
    /// the brook, ending in the sea's water and nothing else, runs to its end; ending in a pool, it enters where its
    /// line crosses the pool's shore, not at its last point; ending half its width short of a shore, its ribbon
    /// reaches the lake, so it enters at its last point, and further short it ends in none. Through a U-shaped lake,
    /// a river enters at its line's last crossing into it, on its last stretch or, where that lies wholly inside,
    /// an earlier one, and a river wholly inside enters at its end. It comes to rest over the 24 m before, or its
    /// second half where it's shorter than 48 m, never over a fall's face or foot foam: past the foam, on into the
    /// lake where there's too little room before it, and not at all where there's none; a lake is no river.
    #[test]
    fn a_river_comes_to_rest_only_where_it_ends_in_a_lake() {
        use crate::water::river::{
            FLOW_JOIN, FLOW_JOIN_LEAST, FLOW_JOIN_SLOWEST, foot_foam_end, rest_least, rest_reach,
        };
        use crate::water::river_mouth;
        let mut document = document();
        document.water = water_bodies();
        let moat = document.water[0].clone();
        let brook = document.water[1].clone();
        let lake = |name: &str, outline: Vec<[f32; 2]>| WaterBody {
            name: name.to_owned(),
            shape: WaterShape::Lake { outline, height: 0.5 },
            probe: None,
            ..moat.clone()
        };
        let river = |name: &str, line: &[[f32; 2]]| WaterBody {
            name: name.to_owned(),
            shape: WaterShape::River {
                points: line
                    .iter()
                    .map(|&[x, z]| RiverPoint { at: [x, 1.0, z], width: 2.0, speed: 1.0 })
                    .collect(),
            },
            ..brook.clone()
        };
        let with = |bodies: Vec<WaterBody>| {
            let mut document = document.clone();
            document.water.extend(bodies);
            cook(&document)
        };
        let mouth_of = |zone: Zone, name: &str| {
            let bytes = zone.to_cooked().expect("write");
            let read = Zone::read(&bytes).expect("reads");
            let id = |name: &str| {
                let volume = read.simulation.water.iter().find(|volume| volume.name == name).expect("there");
                volume.id.to_native()
            };
            assert_eq!(river_mouth(&read.simulation.water, id("moat")), None, "a lake is no river");
            river_mouth(&read.simulation.water, id(name))
        };
        let close = |found: Option<[f32; 2]>, mouth: Option<[f32; 2]>| match (found, mouth) {
            (Some(found), Some(mouth)) => {
                let apart = (found[0] - mouth[0]).abs().max((found[1] - mouth[1]).abs());
                assert!(apart < 1e-3, "{found:?} against {mouth:?}");
            }
            (found, mouth) => assert_eq!(found, mouth),
        };
        // The brook runs from (20, -40) to (24, -20), 3 m wide at its end: 20.4 m across the ground.
        let length = (4.0f32 * 4.0 + 20.0 * 20.0).sqrt();
        let box_from = |z: f32| vec![[20.0, z], [28.0, z], [28.0, -10.0], [20.0, -10.0]];
        for (bodies, mouth) in [
            (vec![], None),
            // Its line crosses z = -22 nine tenths of the way along.
            (vec![lake("pool", box_from(-22.0))], Some([0.9 * length, length])),
            // Its last point a metre short of the shore, within half its width.
            (vec![lake("pool", box_from(-19.0))], Some([length, length])),
            // Two metres short: its ribbon stops before the lake.
            (vec![lake("pool", box_from(-18.0))], None),
            // A lake its last point is merely near, listed first, gives way to the one holding it, which it enters
            // where it crosses z = -21, nineteen twentieths of the way.
            (
                vec![
                    lake("beside", vec![[25.2, -21.0], [30.0, -21.0], [30.0, -10.0], [25.2, -10.0]]),
                    lake("pool", vec![[21.0, -21.0], [25.0, -21.0], [25.0, -10.0], [21.0, -10.0]]),
                ],
                Some([0.95 * length, length]),
            ),
            // Only the lake beside it: it ends at its shore, entering at its end.
            (
                vec![lake("beside", vec![[25.2, -21.0], [30.0, -21.0], [30.0, -10.0], [25.2, -10.0]])],
                Some([length, length]),
            ),
        ] {
            close(mouth_of(with(bodies), "brook"), mouth);
        }
        // A U open to +z: its arms x 40 to 50 and 60 to 70 from z 8 to 20, its base z 0 to 8.
        let u = || {
            lake(
                "u",
                vec![
                    [40.0, 0.0],
                    [70.0, 0.0],
                    [70.0, 20.0],
                    [60.0, 20.0],
                    [60.0, 8.0],
                    [50.0, 8.0],
                    [50.0, 20.0],
                    [40.0, 20.0],
                ],
            )
        };
        for (line, mouth) in [
            // Its last stretch crosses into the right arm, out of it and into the left: the last crossing counts.
            (vec![[80.0, 14.0], [75.0, 14.0], [45.0, 14.0]], [30.0, 35.0]),
            // Its last stretch lies in the base: the stretch before crosses into it, two thirds of the way.
            (vec![[80.0, 4.0], [65.0, 4.0], [55.0, 4.0]], [10.0, 25.0]),
            // Wholly inside: no crossing, so it enters at its end.
            (vec![[45.0, 2.0], [55.0, 2.0], [65.0, 2.0]], [20.0, 20.0]),
        ] {
            close(mouth_of(with(vec![u(), river("creek", &line)]), "creek"), Some(mouth));
        }
        // Fast water and slow, in metres a second.
        const FAST: f32 = 3.0;
        const SLOW: f32 = 1.0;
        assert_eq!(rest_reach(None, None, FAST), [0.0, 0.0], "a river ending in no lake runs to its end");
        assert_eq!(rest_reach(Some([48.0, 48.0]), None, FAST), [48.0 - FLOW_JOIN, 48.0]);
        assert_eq!(rest_reach(Some([100.0, 108.4]), None, FAST), [76.0, 100.0], "it rests before it enters");
        assert_eq!(
            rest_reach(Some([10.0, 10.0]), None, FAST),
            [5.0, 10.0],
            "a short river runs its first half"
        );
        // A fall well upstream leaves the rest alone; one near the mouth starts it past its foot's foam, which
        // reaches 2.5 m past its foot, or 0.3 of its width there, and half a metre more.
        assert_eq!(foot_foam_end(70.0, 4.0), 73.0);
        assert_eq!(foot_foam_end(70.0, 10.0), 73.5);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(foot_foam_end(70.0, 10.0)), FAST), [76.0, 100.0]);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(foot_foam_end(80.0, 10.0)), FAST), [83.5, 100.0]);
        // A fall at the mouth: past its foam on into the lake where the river goes on far enough, at most 24 m
        // past it; where no rest fits past the foam, none, and it meets the lake at its speed.
        let foam = foot_foam_end(91.0, 10.0);
        assert!(100.0 - foam < FLOW_JOIN_SLOWEST);
        assert_eq!(rest_reach(Some([100.0, 108.4]), Some(foam), FAST), [foam, 108.4]);
        assert_eq!(rest_reach(Some([100.0, 130.0]), Some(foam), FAST), [foam, foam + FLOW_JOIN]);
        assert_eq!(rest_reach(Some([100.0, 104.0]), Some(foam), FAST), [0.0, 0.0]);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(foam), FAST), [0.0, 0.0]);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(foot_foam_end(100.0, 10.0)), FAST), [0.0, 0.0]);
        // The least rest past a fall's foam goes with the river's speed where it enters: 12 m for fast water, down
        // to 6 m for slow, five metres a metre a second between.
        assert_eq!(rest_least(FAST), FLOW_JOIN_LEAST);
        assert_eq!(rest_least(SLOW), FLOW_JOIN_SLOWEST);
        assert_eq!(rest_least(0.0), FLOW_JOIN_SLOWEST);
        assert_eq!(rest_least(1.8), 9.0);
        // So slow water whose foam ends 6 to 12 m before the lake rests there, where fast water can't...
        let near = foot_foam_end(88.0, 10.0);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(near), SLOW), [near, 100.0]);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(near), FAST), [0.0, 0.0]);
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(near), 1.8), [0.0, 0.0], "8.5 m is under 9");
        // ...rests on into the lake over less...
        assert_eq!(rest_reach(Some([100.0, 104.0]), Some(foam), SLOW), [foam, 104.0]);
        // ...and still not where even 6 m won't fit.
        assert_eq!(rest_reach(Some([100.0, 100.0]), Some(foam), SLOW), [0.0, 0.0]);
        // A short river with no fall rests over its second half whatever its speed.
        assert_eq!(rest_reach(Some([10.0, 10.0]), None, SLOW), [5.0, 10.0]);
    }

    /// A river's reading is presentation: never in the digest; a cook gives each river the one its geometry names,
    /// by the body's name; and a reader refuses one that isn't a river's, one whose stretches aren't its points'
    /// or run on from nothing, a steep stretch in no fall, a fall away from its stretches or of no width, and a site
    /// with no strength.
    #[test]
    fn river_readings_leave_the_digest_alone_and_are_checked() {
        use crate::water::{CookedFall, CookedRiver};
        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let read = river_zone();
        assert_eq!(digest_of(&read), digest_of(&water_zone()), "a reading isn't the simulation's");
        let bytes = read.to_cooked().expect("write");
        let back = Zone::read(&bytes).expect("read");
        let brook =
            back.presentation.water.iter().find_map(|surface| surface.river.as_ref()).expect("its reading");
        assert_eq!(brook.sites[0].kind.to_native(), crate::water::WaterSiteKind::Rapids);

        let mut document = document();
        document.water = water_bodies();
        let rivers = [("brook".to_owned(), brook_reading())].into();
        let cooked = document.cook(ZoneGeometry { rivers, ..geometry() }).expect("cooks");
        // Its sites cook into the zone's placed effects too (M6 H3b): `a_rivers_sites_cook_into_its_cells_placed_effects`.
        assert_eq!(
            cooked.presentation.water, read.presentation.water,
            "the cook gives the brook its reading"
        );
        assert_eq!(cooked.simulation, read.simulation);

        let brook = read.simulation.water.iter().position(|volume| volume.name == "brook").expect("there");
        let moat = read.simulation.water.iter().position(|volume| volume.name == "moat").expect("there");
        let refused = |change: &dyn Fn(&mut Zone), expected: &str| {
            let mut zone = read.clone();
            change(&mut zone);
            let message = Zone::read(&zone.to_cooked().expect("write")).expect_err(expected).to_string();
            assert!(message.contains(expected), "`{message}` must say `{expected}`");
        };
        fn reading(zone: &mut Zone, brook: usize) -> &mut CookedRiver {
            zone.presentation.water[brook].river.as_mut().expect("the brook's")
        }
        refused(&|zone| zone.presentation.water[moat].river = Some(brook_reading()), "isn't a river");
        refused(
            &|zone| reading(zone, brook).stretches.push(brook_reading().stretches[0]),
            "2 stretches for 2 points",
        );
        refused(&|zone| reading(zone, brook).stretches[0].along[0] = 1.0, "run on");
        refused(&|zone| reading(zone, brook).stretches[0].way = [1.0, 1.0], "unit vector");
        refused(&|zone| reading(zone, brook).stretches[0].fall = true, "in no fall");
        refused(
            &|zone| {
                reading(zone, brook).falls.push(CookedFall {
                    stretches: [0, 0],
                    lip: [20.0, 1.0, -40.0],
                    foot: [24.0, 0.5, -20.0],
                    along: [0.0, 20.4],
                    width: [2.0, 3.0],
                });
            },
            "whole run of steep stretches",
        );
        // The brook's one stretch as a fall: its band along the river is that stretch's, its widths a river's.
        let falling = |zone: &mut Zone| {
            let reading = reading(zone, brook);
            reading.stretches[0].fall = true;
            reading.falls.push(CookedFall {
                stretches: [0, 0],
                lip: [20.0, 1.0, -40.0],
                foot: [24.0, 0.5, -20.0],
                along: [0.0, 20.396_078],
                width: [2.0, 3.0],
            });
        };
        refused(&falling, "fall flag disagrees");
        let mut fall = read.clone();
        falling(&mut fall);
        let WaterShape::River { points } = &mut fall.simulation.water[brook].shape else { unreachable!() };
        points[0].at[1] = 30.0;
        reading(&mut fall, brook).falls[0].lip[1] = 30.0;
        Zone::read(&fall.to_cooked().expect("write")).expect("a whole fall reads");
        let mut uphill = read.clone();
        let WaterShape::River { points } = &mut uphill.simulation.water[brook].shape else { unreachable!() };
        points[1].at[1] = 30.0;
        Zone::read(&uphill.to_cooked().expect("write")).expect("uphill without a fall");
        falling(&mut uphill);
        reading(&mut uphill, brook).falls[0].foot[1] = 30.0;
        let message = Zone::read(&uphill.to_cooked().expect("write")).expect_err("uphill fall").to_string();
        assert!(message.contains("fall flag disagrees"), "{message}");
        let elsewhere = |zone: &mut Zone| {
            falling(zone);
            reading(zone, brook).falls[0].along[1] = 30.0;
        };
        refused(&elsewhere, "its place along the river isn't its stretches'");
        let narrow = |zone: &mut Zone| {
            falling(zone);
            reading(zone, brook).falls[0].width[0] = -1.0;
        };
        refused(&narrow, "its widths aren't a river's");
        refused(&|zone| reading(zone, brook).sites[0].strength = 0.0, "strength");
        refused(&|zone| reading(zone, brook).sites[0].position[1] = f32::NAN, "site 0");
    }

    /// Version 14 bytes, as M6 W3a cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone whose rivers have no readings and whose bytes are those it had at this version, its
    /// surfaces' meshes kept.
    #[test]
    fn a_version_14_zone_upgrades_to_one_without_river_readings() {
        let current = drawn_water_zone();
        let old = v14::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 14") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 14 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let dropped = Zone::upgrade(&v14::write(&river_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.water.iter().all(|surface| surface.river.is_none()), "no readings");
        let atmosphere = atmosphere_zone();
        let kept = Zone::upgrade(&v14::write(&atmosphere)).expect("reads").expect("rewritten");
        let kept = Zone::read(&kept).expect("read").presentation.atmosphere.to_native();
        assert_eq!(kept, atmosphere.presentation.atmosphere, "atmosphere volumes come through");
    }

    /// [`zone`] with terrain over cells (0, 0) and (1, 0) of its 32 m grid: heights rising along +X and a hole in
    /// the first, a tile each in the presentation.
    fn terrain_zone() -> Zone {
        use crate::terrain::{
            CookedFieldCell, CookedTerrainCell, CookedTerrainField, CookedZoneTerrain, hole_words,
        };
        let mut zone = zone();
        let side = 33;
        let cell = |x: i32| {
            let heights =
                (0..side * side).map(|index| ((x as u32 * 32 + index % side) * 100) as u16).collect();
            let mut holes = vec![0; hole_words(side)];
            if x == 0 {
                holes[3] = 1 << 7;
            }
            CookedFieldCell { coord: [x, 0], heights, holes }
        };
        zone.simulation.terrain = Some(CookedTerrainField {
            spacing: 1.0,
            side,
            height_min: -4.0,
            height_max: 60.0,
            cells: vec![cell(0), cell(1)],
        });
        let tile =
            |x: i32| CookedTerrainCell { coord: [x, 0], tile: AssetId::from_bytes([0x40 + x as u8; 16]) };
        zone.presentation.terrain = Some(CookedZoneTerrain {
            layers: AssetId::from_bytes([0x3f; 16]),
            spacing: 1.0,
            side,
            height_min: -4.0,
            height_max: 60.0,
            cells: vec![tile(0), tile(1)],
        });
        zone
    }

    /// [`digest_pins`] for a zone with terrain, which only such a zone's digest writes: its heights and holes move
    /// it from the same zone's without, and it's pinned the same way (`sapphire_zone terrain digest` in a job's
    /// log). The presentation's tiles, which differ by cook, aren't in it.
    #[test]
    fn terrain_moves_the_digest_and_is_pinned() {
        use std::io::Write as _;

        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let terrain = terrain_zone();
        let digest = digest_of(&terrain);
        assert_ne!(digest, digest_of(&zone()), "terrain is in the digest");
        let mut mobile = terrain.clone();
        let tiles = mobile.presentation.terrain.as_mut().expect("terrain");
        (tiles.spacing, tiles.side) = (2.0, 17);
        assert_eq!(digest_of(&mobile), digest, "a cook's tiles aren't");
        let mut hole = terrain.clone();
        hole.simulation.terrain.as_mut().expect("terrain").cells[1].holes[0] = 1;
        assert_ne!(digest_of(&hole), digest, "a hole is");
        let line = format!("sapphire_zone terrain digest {digest:#018x} on {}\n", std::env::consts::ARCH);
        std::io::stderr().write_all(line.as_bytes()).expect("stderr takes it");
        assert_eq!(digest, 0x7a4c_e71a_551d_0cf6, "the terrain digest moved; {line}");
    }

    /// What a reader leans on of a zone's terrain is checked, whatever wrote it.
    #[test]
    fn a_zones_terrain_is_checked_in_both_halves() {
        let refused = |edit: &dyn Fn(&mut Zone), expected: &str| {
            let mut zone = terrain_zone();
            edit(&mut zone);
            let message = Zone::read(&zone.to_cooked().expect("write")).expect_err(expected).to_string();
            assert!(message.contains(expected), "{expected}: {message}");
        };
        Zone::read(&terrain_zone().to_cooked().expect("write")).expect("a cook's terrain reads");
        let field = |zone: &mut Zone| zone.simulation.terrain.as_mut().expect("terrain").clone();
        let set = |zone: &mut Zone, field| zone.simulation.terrain = Some(field);
        refused(&|zone| zone.presentation.terrain = None, "one half of the zone");
        refused(&|zone| zone.presentation.cell_size = 16.0, "isn't a 16 m cell's");
        refused(
            &|zone| {
                let mut terrain = field(zone);
                terrain.cells[1].heights[0] += 1;
                set(zone, terrain);
            },
            "differ from a neighbour's at edge sample 0",
        );
        refused(
            &|zone| {
                let mut terrain = field(zone);
                terrain.cells.swap(0, 1);
                set(zone, terrain);
            },
            "ascending",
        );
        refused(
            &|zone| {
                let mut terrain = field(zone);
                terrain.cells[0].heights.pop();
                set(zone, terrain);
            },
            "doesn't hold",
        );
        refused(
            &|zone| {
                let mut terrain = field(zone);
                terrain.height_max = -10.0;
                set(zone, terrain);
            },
            "span",
        );
        refused(&|zone| zone.presentation.terrain.as_mut().expect("terrain").side = 32, "aren't its field's");
        refused(&|zone| _ = zone.presentation.terrain.as_mut().expect("terrain").cells.pop(), "one for each");
        // Cells at the ends of `i32`: refused by their reach, with no overflow finding a neighbour.
        for (x, z) in [(i32::MAX - 1, 0), (i32::MIN, 0), (0, i32::MAX - 1), (0, i32::MIN)] {
            refused(
                &|zone| {
                    let mut terrain = field(zone);
                    let next = |a: i32, b: i32| if a == 0 { [a, b + 1] } else { [a + 1, b] };
                    terrain.cells[0].coord = [x, z];
                    terrain.cells[1].coord = next(x, z);
                    set(zone, terrain);
                    let tiles = &mut zone.presentation.terrain.as_mut().expect("terrain").cells;
                    tiles[0].coord = [x, z];
                    tiles[1].coord = next(x, z);
                },
                "reaches past",
            );
        }
    }

    /// A terrain's field is the cook's, so a document's own simulation refuses one by its field.
    #[test]
    fn a_documents_simulation_leaves_its_terrain_to_the_cook() {
        let mut document = document();
        document.simulation().expect("no terrain, no refusal");
        document.terrain = Some(AssetId::from_bytes([0x3e; 16]));
        let message = document.simulation().expect_err("refused").to_string();
        assert!(message.contains("`terrain`") && message.contains("cooked zone"), "{message}");
    }

    /// Version 15 bytes, as M6 H3a cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no terrain whose bytes are those it had at this version and whose digest is the one
    /// it had.
    #[test]
    fn a_version_15_zone_upgrades_to_one_without_terrain() {
        let current = river_zone();
        let old = v15::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 15") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 15 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let dropped = Zone::upgrade(&v15::write(&terrain_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.simulation.terrain.is_none() && read.presentation.terrain.is_none(), "no terrain");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&zone().to_cooked().expect("write")), "the digest it had");
    }

    /// [`zone`] with one wind volume of each kind (M6 Y1b).
    fn wind_zone() -> Zone {
        let mut document = document();
        let volume = |name: &str, falloff, kind| ZoneWindVolume {
            id: name.to_owned(),
            name: name.to_owned(),
            position: [6.0, 1.5, -10.0],
            shape: ZoneShape::Sphere { radius: 4.0 },
            falloff,
            kind,
        };
        document.wind_volumes = vec![
            volume("draught", 0.5, WindKind::Directional { velocity: [1.5, 0.0, -0.5] }),
            volume("eddy", 0.25, WindKind::Vortex { axis: [0.0, 1.0, 0.0], speed: 2.0, inflow: 0.3 }),
            volume("vent", 1.0, WindKind::Burst { speed: 1.5 }),
        ];
        cook(&document)
    }

    /// Wind volumes are presentation: they read back as written, by ascending ID, name no asset, and the digest is
    /// [`digest_pins`'] for the same zone without them.
    #[test]
    fn wind_volumes_read_back_and_leave_the_digest_alone() {
        let zone = wind_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let mut expected = ["draught", "eddy", "vent"];
        expected.sort_unstable_by_key(|name| Name::new(name).as_u64());
        let names: Vec<&str> =
            read.presentation.wind_volumes.iter().map(|volume| volume.name.as_str()).collect();
        assert_eq!(names, expected);
        let eddy = read.presentation.wind_volumes.iter().find(|volume| volume.name == "eddy").expect("there");
        assert_eq!(
            (eddy.position(), eddy.radius.to_native(), eddy.falloff.to_native(), eddy.kind.to_native()),
            (
                [6.0, 1.5, -10.0],
                4.0,
                0.25,
                WindKind::Vortex { axis: [0.0, 1.0, 0.0], speed: 2.0, inflow: 0.3 }
            )
        );
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: wind isn't the simulation's");
        let plain = zone_bytes();
        let plain = Zone::read(&plain).expect("read");
        assert!(plain.presentation.wind_volumes.is_empty(), "a zone placing none cooks none");
        assert_eq!(read.presentation_references(), plain.presentation_references(), "volumes name no asset");
        assert_eq!(read.references(), plain.references());
    }

    #[test]
    fn cooked_wind_volumes_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut Vec<CookedWindVolume>);
        let cases: [(&str, &str, Tamper); 7] = [
            ("an order", "out of order", |volumes| volumes.swap(0, 1)),
            ("a name", "isn't its name's hash", |volumes| volumes[0].name.push('!')),
            ("a radius", "under the 0.01 m", |volumes| volumes[0].radius = 0.005),
            ("a falloff", "isn't from 0 to 1", |volumes| volumes[0].falloff = 1.5),
            ("a place", "isn't finite", |volumes| volumes[0].position[1] = f32::NAN),
            ("a kind", "blows nothing", |volumes| {
                volumes[0].kind = WindKind::Vortex { axis: [0.0; 3], speed: 1.0, inflow: 0.0 };
            }),
            ("a ninth", "more than the 8", |volumes| {
                let more: Vec<CookedWindVolume> = (0..6)
                    .map(|index| CookedWindVolume { name: format!("gust_{index}"), ..volumes[0].clone() })
                    .map(|volume| CookedWindVolume { id: Name::new(&volume.name).as_u64(), ..volume })
                    .collect();
                volumes.extend(more);
                volumes.sort_unstable_by_key(|volume| volume.id);
            }),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = wind_zone();
            tamper(&mut tampered.presentation.wind_volumes);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains("wind") && message.contains(expected), "{what}: {message}");
        }
    }

    /// Version 16 bytes, as M6 W12a cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no wind volumes whose bytes are those it had at this version, its rivers' readings,
    /// terrain and atmosphere volumes kept, and whose digest is the one it had.
    #[test]
    fn a_version_16_zone_upgrades_to_one_without_wind_volumes() {
        let current = river_zone();
        let old = v16::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 16") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 16 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        for (what, kept) in [("terrain", terrain_zone()), ("atmosphere volumes", atmosphere_zone())] {
            let upgraded = Zone::upgrade(&v16::write(&kept)).expect("reads").expect("rewritten");
            assert_eq!(
                upgraded.as_slice(),
                kept.to_cooked().expect("write").as_slice(),
                "{what} come through"
            );
        }
        let windy = wind_zone();
        let dropped = Zone::upgrade(&v16::write(&windy)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.wind_volumes.is_empty(), "no wind volumes");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&windy.to_cooked().expect("write")), "the digest it had");
    }

    /// [`zone`] with two kinds of ground, one with a print, and a row for each of [`colliders`]' two (M6 A6).
    fn surface_zone() -> Zone {
        let mut document = document();
        let print = Print { shape: 3, shade: [0.8, 0.85, 0.75], lifetime: 30.0, refill: Refill::Wetness };
        document.surfaces = Some(ZoneSurfaces {
            kinds: vec![
                SurfaceKind { name: "stone".to_owned(), print: None },
                SurfaceKind { name: "grass".to_owned(), print: Some(print) },
            ],
            colliders: vec![
                ColliderSurface { collider: "ground".to_owned(), surface: "grass".to_owned() },
                ColliderSurface { collider: "crate".to_owned(), surface: "stone".to_owned() },
            ],
            terrain: None,
            layers: Vec::new(),
        });
        cook(&document)
    }

    /// Surfaces are presentation: they read back as written, rows by collider name, name no asset, and the digest is
    /// [`digest_pins`'] for the same zone without them.
    #[test]
    fn surfaces_read_back_and_leave_the_digest_alone() {
        let zone = surface_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let surfaces = read.presentation.surfaces.as_ref().expect("surfaces");
        let rows: Vec<(&str, u8)> =
            surfaces.colliders.iter().map(|row| (row.collider.as_str(), row.surface)).collect();
        assert_eq!(rows, [("crate", 0), ("ground", 1)]);
        let print = surfaces.kinds[1].print.as_ref().expect("grass prints");
        assert_eq!((print.shape, print.lifetime.to_native()), (3, 30.0));
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(
            digest, 0x15dc_b5da_8e03_1351,
            "digest_pins's: the ground's kinds aren't the simulation's"
        );
        let plain = zone_bytes();
        let plain = Zone::read(&plain).expect("read");
        assert!(plain.presentation.surfaces.is_none(), "a zone naming none cooks none");
        assert_eq!(read.presentation_references(), plain.presentation_references(), "surfaces name no asset");
        assert_eq!(read.references(), plain.references());
    }

    #[test]
    fn cooked_surfaces_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut CookedSurfaces);
        let cases: [(&str, &str, Tamper); 7] = [
            ("a layer's kind", "past the 2", |surfaces| {
                surfaces.layers = vec![CookedLayerSurface { layer: 3, surface: 2 }];
            }),
            ("a layer twice", "out of order", |surfaces| {
                surfaces.layers = vec![CookedLayerSurface { layer: 3, surface: 0 }; 2];
            }),
            ("an order", "out of order", |surfaces| surfaces.colliders.swap(0, 1)),
            ("a kind", "past the 2", |surfaces| surfaces.colliders[0].surface = 2),
            ("a terrain", "past the 2", |surfaces| surfaces.terrain = Some(7)),
            ("a twin", "named twice", |surfaces| surfaces.kinds[1].name = "stone".to_owned()),
            ("a print", "lifetime", |surfaces| {
                if let Some(print) = &mut surfaces.kinds[1].print {
                    print.lifetime = f32::NAN;
                }
            }),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = surface_zone();
            tamper(tampered.presentation.surfaces.as_mut().expect("surfaces"));
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains("surfaces") && message.contains(expected), "{what}: {message}");
        }
    }

    /// Version 17 bytes, as M6 Y1b cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no surfaces whose bytes are those it had at this version, its wind volumes and terrain
    /// kept, and whose digest is the one it had.
    #[test]
    fn a_version_17_zone_upgrades_to_one_without_surfaces() {
        let current = wind_zone();
        let old = v17::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 17") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 17 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let kept = terrain_zone();
        let upgraded = Zone::upgrade(&v17::write(&kept)).expect("reads").expect("rewritten");
        assert_eq!(upgraded.as_slice(), kept.to_cooked().expect("write").as_slice(), "terrain comes through");
        let grounded = surface_zone();
        let dropped = Zone::upgrade(&v17::write(&grounded)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.surfaces.is_none(), "no surfaces");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&grounded.to_cooked().expect("write")), "the digest it had");
    }

    /// [`zone`] with two grapple anchors (M6 A18), one with a facing.
    fn anchor_zone() -> Zone {
        let mut zone = zone();
        let anchor = |name: &str, position: [f32; 3], facing: Option<[f32; 2]>| CookedAnchor {
            id: Name::new(name).as_u64(),
            name: name.to_owned(),
            position,
            reach: 12.0,
            facing,
        };
        let mut anchors =
            vec![anchor("beam", [2.0, 6.0, -3.0], None), anchor("gap", [-4.0, 5.0, 1.0], Some([0.0, 60.0]))];
        anchors.sort_unstable_by_key(|anchor| anchor.id);
        zone.simulation.anchors = anchors;
        zone
    }

    /// [`digest_pins`] for a zone with grapple anchors (M6 A18), which only such a zone's digest writes: they move
    /// it from the same zone's without, each of their numbers does, and it's pinned the same way (`sapphire_zone
    /// anchors digest` in a job's log). It moves when the anchors section's text or order changes.
    #[test]
    fn anchors_move_the_digest_and_are_pinned() {
        use std::io::Write as _;

        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let digest = digest_of(&anchor_zone());
        assert_ne!(digest, digest_of(&zone()), "anchors are in the digest");
        let spoils: [fn(&mut CookedAnchor); 3] = [
            |anchor| anchor.position[1] += 0.5,
            |anchor| anchor.reach = 11.0,
            |anchor| anchor.facing = Some([90.0, 60.0]),
        ];
        for spoil in spoils {
            let mut moved = anchor_zone();
            spoil(&mut moved.simulation.anchors[0]);
            assert_ne!(digest_of(&moved), digest, "each number is in the digest");
        }
        let line = format!("sapphire_zone anchors digest {digest:#018x} on {}\n", std::env::consts::ARCH);
        std::io::stderr().write_all(line.as_bytes()).expect("stderr takes it");
        assert_eq!(digest, 0x522d_78e2_3ab0_308b, "the anchors digest moved; {line}");
    }

    /// A cooked zone's anchors are held as a cook writes them: by ascending ID, each its name's hash, its reach
    /// and its facing within their limits.
    #[test]
    fn a_cooked_zones_bad_anchors_are_refused() {
        type Tamper = fn(&mut Vec<CookedAnchor>);
        let cases: [(&str, Tamper); 4] = [
            ("out of order", |anchors| anchors.swap(0, 1)),
            ("hash", |anchors| anchors[0].id ^= 1),
            ("m isn't from", |anchors| anchors[0].reach = 40.0),
            ("0°", |anchors| anchors[0].facing = Some([0.0, 0.0])),
        ];
        for (expected, tamper) in cases {
            let mut tampered = anchor_zone();
            tamper(&mut tampered.simulation.anchors);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(expected).to_string();
            assert!(message.contains("anchor") && message.contains(expected), "{expected}: {message}");
        }
    }

    fn sound_zone() -> Zone {
        let mut document = document();
        let cue = AssetId::from_text("4a1c2f0e-0b6d-4d43-9a57-3c41e6a8b201");
        let hours = Some(crate::sounds::Hours { from: 5.0, to: 19.5 });
        document.sounds = Some(crate::sounds::ZoneSounds {
            emitters: vec![crate::sounds::SoundEmitter {
                name: "fountain".to_owned(),
                position: [2.0, 0.6, -4.0],
                cue,
                hours: None,
            }],
            beds: vec![crate::sounds::SoundBed {
                name: "square".to_owned(),
                position: [0.0, 4.0, 0.0],
                shape: ZoneShape::Box { half_extents: [30.0, 4.0, 30.0], yaw: 0.0 },
                edge: 8.0,
                cue,
                hours,
            }],
            scatterers: vec![crate::sounds::SoundScatterer {
                name: "birds".to_owned(),
                position: [0.0, 6.0, 0.0],
                shape: ZoneShape::Sphere { radius: 20.0 },
                every: 6.0,
                jitter: 0.5,
                seed: 0,
                cue,
                hours,
            }],
        });
        cook(&document)
    }

    /// Sounds are presentation: they read back as written, name no asset the zone loads, and the digest is
    /// [`digest_pins`'] for the same zone without them.
    #[test]
    fn sounds_read_back_and_leave_the_digest_alone() {
        let zone = sound_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        assert_eq!(read.presentation.sounds.to_native(), zone.presentation.sounds);
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: a zone's ambience isn't the simulation's");
        let plain = zone_bytes();
        let plain = Zone::read(&plain).expect("read");
        assert!(plain.presentation.sounds.emitters.is_empty(), "a zone naming none cooks none");
        assert_eq!(read.presentation_references(), plain.presentation_references(), "sounds name no asset");
        assert_eq!(read.references(), plain.references());
    }

    #[test]
    fn cooked_sounds_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut CookedZoneSounds);
        let cases: [(&str, &str, Tamper); 5] = [
            ("an edge", "isn't from 0 to 100 m", |sounds| sounds.beds[0].edge = -1.0),
            ("an interval", "s isn't from", |sounds| sounds.scatterers[0].every = 0.0),
            ("a shape", "extents", |sounds| {
                sounds.scatterers[0].shape = ZoneShape::Sphere { radius: f32::NAN }
            }),
            ("hours", "aren't each from 0", |sounds| {
                sounds.emitters[0].hours = Some(crate::sounds::Hours { from: 3.0, to: 30.0 })
            }),
            ("an ID", "sounds.emitters", |sounds| sounds.emitters[0].id ^= 1),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = sound_zone();
            tamper(&mut tampered.presentation.sounds);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains("sounds") && message.contains(expected), "{what}: {message}");
        }
    }

    /// Version 18 bytes, as M6 A6 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no anchors and no sounds whose bytes are those it had at this version, its surfaces
    /// and terrain kept, and whose digest is the one it had.
    #[test]
    fn a_version_18_zone_upgrades_to_one_without_anchors() {
        let current = surface_zone();
        let old = v18::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 18") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 18 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let kept = terrain_zone();
        let upgraded = Zone::upgrade(&v18::write(&kept)).expect("reads").expect("rewritten");
        assert_eq!(upgraded.as_slice(), kept.to_cooked().expect("write").as_slice(), "terrain comes through");
        let dropped = Zone::upgrade(&v18::write(&anchor_zone())).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").simulation.anchors.is_empty(), "no anchors");
        let quiet = Zone::upgrade(&v18::write(&sound_zone())).expect("reads").expect("rewritten");
        assert!(Zone::read(&quiet).expect("read").presentation.sounds.emitters.is_empty(), "no sounds");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(
            digest(&dropped),
            digest(&zone().to_cooked().expect("write")),
            "the digest it had, with none"
        );
    }

    /// A cook's proxies (M6 J7b) land by the cell's index, a cell without one has none, and a zone with none lists
    /// none; a proxy for a place with nothing in it is refused, and so is a list that isn't a cell's each.
    #[test]
    fn a_cells_proxy_is_named_by_its_index() {
        let document = document();
        let cell = Place::Cell(CellCoord { x: 1, z: -1 });
        let proxy = AssetId::from_bytes([9; 16]);
        let named = ZoneGeometry { proxies: [(cell, proxy)].into(), ..geometry() };
        let zone = document.cook(named).expect("cooks");
        let presentation = &zone.presentation;
        assert_eq!(presentation.proxies.len(), presentation.cells.len());
        let index = presentation.cells.iter().position(|cooked| cooked.coord == [1, -1]).expect("the cell");
        assert_eq!(presentation.proxies[index], Some(proxy));
        assert_eq!(presentation.proxies.iter().flatten().count(), 1, "the others have none");
        let bytes = zone.to_cooked().expect("writes");
        let read = Zone::read(&bytes).expect("reads");
        assert!(read.presentation_references().contains(&proxy));
        assert!(!read.references().contains(&proxy));
        let read: Vec<Option<AssetId>> =
            read.presentation.proxies.iter().map(|proxy| proxy.as_ref().copied()).collect();
        assert_eq!(read, presentation.proxies);
        assert!(cook(&document).presentation.proxies.is_empty(), "none asked, none listed");
        let nowhere = Place::Cell(CellCoord { x: 40, z: 40 });
        let misplaced = ZoneGeometry { proxies: [(nowhere, proxy)].into(), ..geometry() };
        assert!(document.cook(misplaced).expect_err("nothing there").to_string().contains("proxies"));
        let mut short = cook(&document);
        short.presentation.proxies = vec![None];
        let error = Zone::read(&short.to_cooked().expect("writes")).expect_err("one short").to_string();
        assert!(error.contains("proxies"), "{error}");
    }

    /// A zone with surfaces as version 24's own code cooked it (M6 V2's, before W13b): the surface zone's bytes,
    /// written by that version's live types, not through the frozen reader that reads them.
    const SURFACES_V24: &[u8] = include_bytes!("../testdata/surfaces.v24.szone");

    /// Version 24 bytes, as M6 V2 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone whose surfaces name no layer's kind and whose bytes are those it had at this version (so
    /// its digest is the one it had). The frozen reader writes those very bytes again, so its layout is version
    /// 24's, not today's.
    #[test]
    fn a_version_24_cook_upgrades_to_surfaces_naming_no_layers_kind() {
        let mut old: AlignedVec = AlignedVec::new();
        old.extend_from_slice(SURFACES_V24);
        assert_eq!(sapphire_serialize::cooked::schema_version::<Zone>(&old).expect("a zone's header"), 24);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 24") && message.contains("recook"), "{message}");
        let current = surface_zone();
        assert_eq!(v24::write(&current).as_slice(), SURFACES_V24, "the frozen reader is version 24's layout");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 24 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
    }

    /// Every frozen reader from version 18's surfaces (M6 A6) to the last before a layer's kind reads them as
    /// they were written, with no layers' rows: a zone written with one comes back with its colliders' rows and
    /// none of a layer's, so none reads today's surfaces type in their place.
    #[test]
    fn every_frozen_reader_since_surfaces_reads_them_with_no_layers_kind() {
        let mut layered = surface_zone();
        let surfaces = layered.presentation.surfaces.as_mut().expect("surfaces");
        surfaces.layers = vec![CookedLayerSurface { layer: 2, surface: 0 }];
        type Writer = fn(&Zone) -> AlignedVec;
        let writers: [(u32, Writer); 7] = [
            (18, v18::write),
            (19, v19::write),
            (20, v20::write),
            (21, v21::write),
            (22, v22::write),
            (23, v23::write),
            (24, v24::write),
        ];
        for (version, write) in writers {
            let old = write(&layered);
            assert_eq!(sapphire_serialize::cooked::schema_version::<Zone>(&old).expect("header"), version);
            let upgraded = Zone::upgrade(&old).expect("reads").expect("rewritten");
            let read = Zone::read(&upgraded).expect("read");
            let surfaces = read.presentation.surfaces.as_ref().expect("surfaces");
            assert!(surfaces.layers.is_empty(), "version {version}: no layer's kind");
            assert_eq!(surfaces.colliders.len(), 2, "version {version}: its collider rows kept");
        }
    }

    /// Version 21 bytes, as M6 N9 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no proxies whose bytes are those it had at this version, its placed effects kept, and
    /// whose digest is the one it had.
    #[test]
    fn a_version_21_zone_upgrades_to_one_without_proxies() {
        let current = effect_zone();
        let old = v21::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 21") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 21 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let mut proxied = effect_zone();
        proxied.presentation.proxies =
            vec![Some(AssetId::from_bytes([7; 16])); proxied.presentation.cells.len()];
        let dropped = Zone::upgrade(&v21::write(&proxied)).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.proxies.is_empty(), "no proxies");
        assert_eq!(read.presentation.effects.len(), current.presentation.effects.len(), "its effects kept");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&proxied.to_cooked().expect("write")), "the digest it had");
    }

    /// Version 19 bytes, as M6 A18 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no sounds whose bytes are those it had at this version, its surfaces and anchors
    /// kept, and whose digest is the one it had.
    #[test]
    fn a_version_19_zone_upgrades_to_one_without_sounds() {
        let current = surface_zone();
        let old = v19::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 19") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 19 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let kept = anchor_zone();
        let upgraded = Zone::upgrade(&v19::write(&kept)).expect("reads").expect("rewritten");
        assert_eq!(upgraded.as_slice(), kept.to_cooked().expect("write").as_slice(), "anchors come through");
        let sounding = sound_zone();
        let dropped = Zone::upgrade(&v19::write(&sounding)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.sounds.emitters.is_empty(), "no sounds");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&sounding.to_cooked().expect("write")), "the digest it had");
    }

    /// [`document`] with placed effects (M6 N9): two in the gate's cell, one by the well in a cell that holds
    /// nothing else, and one in the backdrop.
    fn effect_zone() -> Zone {
        let mut document = document();
        let placed = |id: &str, effect: &str, position: [f32; 3]| crate::effects::EffectPlacement {
            id: id.to_owned(),
            effect: effect.to_owned(),
            position,
            looped: true,
            ..crate::effects::EffectPlacement::default()
        };
        document.effects = vec![
            placed("brazier", "ember_drift", [41.0, 1.0, -8.0]),
            crate::effects::EffectPlacement {
                turn: 90.0,
                hours: Some(crate::sounds::Hours { from: 18.0, to: 6.0 }),
                looped: false,
                ..placed("dust", "dust_puff", [40.0, 0.0, -10.0])
            },
            placed("well", "ember_drift", [10.0, 0.5, 100.0]),
            crate::effects::EffectPlacement {
                backdrop: true,
                ..placed("far", "ember_drift", [900.0, 0.0, 900.0])
            },
        ];
        cook(&document)
    }

    /// Placed effects are presentation: each cooks into its place, a cell that holds nothing else made for one, the
    /// backdrop's first, its turn and window kept; and the digest is the zone's without them.
    #[test]
    fn placed_effects_cook_into_their_places_and_leave_the_digest_alone() {
        let zone = effect_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("reads");
        let presentation = &read.presentation;
        let names = |range: std::ops::Range<usize>| -> Vec<&str> {
            presentation.effects[range].iter().map(|effect| effect.effect.as_str()).collect()
        };
        assert_eq!(names(presentation.effects_of(None)), ["ember_drift"], "the backdrop's");
        let gate = presentation.cells.iter().position(|cell| cell.coord() == CellCoord { x: 1, z: -1 });
        let gate = gate.expect("the gate's cell") as u32;
        assert_eq!(names(presentation.effects_of(Some(gate))), ["ember_drift", "dust_puff"], "in order");
        let well = presentation.cells.iter().position(|cell| cell.coord() == CellCoord { x: 0, z: 3 });
        let well = well.expect("a cell made for the well's effect");
        let contents = &presentation.cells[well].contents;
        assert!(contents.mesh.is_none() && contents.instances().is_empty() && contents.lights().is_empty());
        assert_eq!(contents.bounds().min, [10.0, 0.5, 100.0], "its bounds are its effect's point");
        assert_eq!(names(presentation.effects_of(Some(well as u32))), ["ember_drift"]);
        let dust = &presentation.effects[presentation.effects_of(Some(gate)).end - 1];
        assert_eq!(dust.hours(), Some(crate::sounds::Hours { from: 18.0, to: 6.0 }));
        assert!(!dust.looped);
        let turned = glam::Quat::from_array(dust.rotation()) * glam::Vec3::X;
        assert!(turned.distance(-glam::Vec3::Z) < 1e-5, "a quarter turn about +Y: {turned}");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&bytes), digest(&zone_without_effects(&zone)), "the digest it has without them");
    }

    /// `zone` cooked with no effects: what its document cooks to without them.
    fn zone_without_effects(zone: &Zone) -> AlignedVec {
        let mut bare = zone.clone();
        bare.presentation.effects.clear();
        bare.to_cooked().expect("write")
    }

    /// What a reader can't trust of a cooked zone's effects is refused: a place it hasn't, an order a range can't
    /// take, a point outside its cell, a turn that isn't one, a window that isn't one and a name that's empty.
    #[test]
    fn a_tampered_effect_is_refused() {
        type Tamper = fn(&mut Vec<CookedEffect>);
        let cases: [(&str, Tamper); 6] = [
            ("in cell", |effects| effects[1].cell = Some(999)),
            ("order", |effects| effects.swap(0, 1)),
            ("outside its cell", |effects| effects[1].position[0] += 64.0),
            ("unit length", |effects| effects[1].rotation = [0.0; 4]),
            ("hours", |effects| effects[1].hours = Some(crate::sounds::Hours { from: 3.0, to: 30.0 })),
            ("empty", |effects| effects[1].effect.clear()),
        ];
        for (expected, tamper) in cases {
            let mut tampered = effect_zone();
            tamper(&mut tampered.presentation.effects);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(expected).to_string();
            assert!(message.contains("effect") && message.contains(expected), "{expected}: {message}");
        }
    }

    /// Version 20 bytes, as M6 U7 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no placed effects whose bytes are those it had at this version, its sounds kept, and
    /// whose digest is the one it had.
    #[test]
    fn a_version_20_zone_upgrades_to_one_without_placed_effects() {
        let current = sound_zone();
        let old = v20::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 20") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 20 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let placed = effect_zone();
        let dropped = Zone::upgrade(&v20::write(&placed)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.effects.is_empty(), "no effects");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&placed.to_cooked().expect("write")), "the digest it had");
    }

    /// [`effect_zone`] with a shelter tile for each of its cells (M6 W6).
    fn shelter_zone() -> Zone {
        let mut zone = effect_zone();
        let cells = zone.presentation.cells.iter().map(|cell| {
            let coord = cell.coord;
            let tile = MESH.sub_asset(&crate::shelter::shelter_part(CellCoord { x: coord[0], z: coord[1] }));
            crate::shelter::CookedShelterCell { coord, tile }
        });
        let texel = crate::shelter::DESKTOP_TEXEL;
        zone.presentation.shelter = Some(CookedZoneShelter { texel, cells: cells.collect() });
        zone
    }

    /// Shelter is presentation: its tiles are named for a packer and the world, and the digest is the zone's
    /// without them; a texel that doesn't divide a cell or tiles out of order are refused.
    #[test]
    fn shelter_tiles_are_named_and_leave_the_digest_alone() {
        let zone = shelter_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("reads");
        let shelter = read.presentation.shelter.as_ref().expect("its shelter");
        let first = &shelter.cells[0];
        let coord = [first.coord[0].to_native(), first.coord[1].to_native()];
        assert_eq!(shelter.tile_of(coord), Some(first.tile));
        assert_eq!(shelter.tile_of([i32::MAX, 0]), None);
        assert!(read.presentation_references().contains(&first.tile));
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&bytes), digest(&effect_zone().to_cooked().expect("write")), "the digest it had");
        let mut odd = shelter_zone();
        odd.presentation.shelter.as_mut().expect("shelter").texel = 0.3;
        let message = Zone::read(&odd.to_cooked().expect("write")).expect_err("odd").to_string();
        assert!(message.contains("shelter") && message.contains("divide"), "{message}");
        let mut swapped = shelter_zone();
        swapped.presentation.shelter.as_mut().expect("shelter").cells.reverse();
        let message = Zone::read(&swapped.to_cooked().expect("write")).expect_err("swapped").to_string();
        assert!(message.contains("ascending"), "{message}");
    }

    /// Version 22 bytes, as M6 J7b cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no shelter whose bytes are those it had at this version, its placed effects and cell
    /// proxies kept, and whose digest is the one it had.
    #[test]
    fn a_version_22_zone_upgrades_to_one_without_shelter() {
        let current = effect_zone();
        let old = v22::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 22") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 22 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let mut sheltered = shelter_zone();
        sheltered.presentation.proxies =
            vec![Some(AssetId::from_bytes([7; 16])); sheltered.presentation.cells.len()];
        let dropped = Zone::upgrade(&v22::write(&sheltered)).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.shelter.is_none(), "no shelter");
        let proxies: Vec<Option<AssetId>> =
            read.presentation.proxies.iter().map(|proxy| proxy.as_ref().copied()).collect();
        assert_eq!(proxies, sheltered.presentation.proxies, "its proxies kept");
        assert_eq!(read.presentation.effects.len(), sheltered.presentation.effects.len(), "its effects kept");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&sheltered.to_cooked().expect("write")), "the digest it had");
    }

    /// [`document`] with three fog volumes (M6 V2): a valley's mist, a cave's haze and a pond's.
    fn fog_zone() -> Zone {
        let mut document = document();
        let volume = |name: &str, shape: ZoneShape, density: f32| crate::ZoneFogVolume {
            id: name.to_owned(),
            name: name.to_owned(),
            position: [6.0, 1.5, -10.0],
            shape,
            density,
            color: None,
            falloff: 0.0,
            edge: 0.0,
            darkness: 0.0,
        };
        document.fog_volumes = vec![
            crate::ZoneFogVolume {
                falloff: 0.3,
                edge: 4.0,
                ..volume("mist", ZoneShape::Ellipsoid { radii: [30.0, 5.0, 20.0], yaw: 20.0 }, 0.08)
            },
            crate::ZoneFogVolume {
                color: Some([0.3, 0.32, 0.4]),
                ..volume("haze", ZoneShape::Box { half_extents: [4.0, 2.0, 6.0], yaw: 0.0 }, 0.05)
            },
            volume("pond", ZoneShape::Sphere { radius: 5.0 }, 0.2),
        ];
        cook(&document)
    }

    /// Fog volumes are presentation: they read back as written, by ascending ID, name no asset, and the digest is
    /// [`digest_pins`'] for the same zone without them.
    #[test]
    fn fog_volumes_read_back_and_leave_the_digest_alone() {
        let zone = fog_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let natives: Vec<CookedFogVolume> =
            read.presentation.fog_volumes.iter().map(|volume| volume.to_native()).collect();
        assert_eq!(natives, zone.presentation.fog_volumes, "as written");
        assert!(natives.windows(2).all(|pair| pair[0].id < pair[1].id), "by ascending ID");
        let haze = natives.iter().find(|volume| volume.name == "haze").expect("there");
        assert_eq!((haze.density, haze.color), (0.05, Some([0.3, 0.32, 0.4])));
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: fog isn't the simulation's");
        let plain = zone_bytes();
        let plain = Zone::read(&plain).expect("read");
        assert!(plain.presentation.fog_volumes.is_empty(), "a zone placing none cooks none");
        assert_eq!(read.presentation_references(), plain.presentation_references(), "volumes name no asset");
        assert_eq!(read.references(), plain.references());
    }

    #[test]
    fn cooked_fog_volumes_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut Vec<CookedFogVolume>);
        let cases: [(&str, &str, Tamper); 7] = [
            ("an order", "out of order", |volumes| volumes.swap(0, 1)),
            ("a name", "isn't its name's hash", |volumes| volumes[0].name.push('!')),
            ("a density", "isn't from 0 to 1", |volumes| volumes[0].density = 1.5),
            ("a colour", "isn't each from 0 to 16", |volumes| volumes[0].color = Some([0.0, f32::NAN, 0.0])),
            ("a place", "isn't finite", |volumes| volumes[0].position[1] = f32::NAN),
            ("a shape", "extents", |volumes| volumes[0].shape = ZoneShape::Sphere { radius: 0.0 }),
            ("a 65th", "more than the 64", |volumes| {
                let more: Vec<CookedFogVolume> = (0..62)
                    .map(|index| CookedFogVolume { name: format!("mist_{index}"), ..volumes[0].clone() })
                    .map(|volume| CookedFogVolume { id: Name::new(&volume.name).as_u64(), ..volume })
                    .collect();
                volumes.extend(more);
                volumes.sort_unstable_by_key(|volume| volume.id);
            }),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = fog_zone();
            tamper(&mut tampered.presentation.fog_volumes);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains("fog") && message.contains(expected), "{what}: {message}");
        }
    }

    /// Version 23 bytes, as M6 W6 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no fog volumes whose bytes are those it had at this version, its shelter kept, and
    /// whose digest is the one it had.
    #[test]
    fn a_version_23_zone_upgrades_to_one_without_fog_volumes() {
        let current = shelter_zone();
        let old = v23::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 23") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 23 bytes are rewritten");
        assert_eq!(
            upgraded.as_slice(),
            current.to_cooked().expect("write").as_slice(),
            "today's very bytes, shelter and all"
        );
        let fogged = fog_zone();
        let dropped = Zone::upgrade(&v23::write(&fogged)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.fog_volumes.is_empty(), "no fog volumes");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&fogged.to_cooked().expect("write")), "the digest it had");
    }

    /// A zone whose fog volume is dark and whose light flickers (M6 V3).
    fn dark_zone() -> Zone {
        let mut document = document();
        document.fog_volumes = vec![crate::ZoneFogVolume {
            id: "cave".to_owned(),
            name: "cave".to_owned(),
            position: [6.0, 1.5, -10.0],
            shape: ZoneShape::Box { half_extents: [8.0, 3.0, 12.0], yaw: 0.0 },
            density: 0.12,
            color: None,
            falloff: 0.0,
            edge: 1.0,
            darkness: 0.9,
        }];
        document.lights[0].flicker = Some(crate::LightFlicker { amplitude: 0.35, rate: 7.0 });
        cook(&document)
    }

    /// The flickering light's flicker, for a tamper.
    fn flickering(zone: &mut Zone) -> &mut CookedFlicker {
        zone.presentation.lights.iter_mut().find_map(|light| light.flicker.as_mut()).expect("one flickers")
    }

    /// A dark volume's darkness and a light's flicker cook into the presentation, flicker phased by the light's
    /// ID, and move no digest; a cooked value the document would refuse is refused by its field.
    #[test]
    fn darkness_and_flicker_cook_as_presentation() {
        let dark = dark_zone();
        let bytes = dark.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        assert_eq!(read.presentation.fog_volumes[0].darkness.to_native(), 0.9);
        let flickers: Vec<CookedFlicker> =
            read.presentation.lights.iter().filter_map(ArchivedCookedLight::flicker).collect();
        let [flicker] = flickers[..] else { panic!("one flickers, the other is steady: {flickers:?}") };
        assert_eq!((flicker.amplitude, flicker.rate), (0.35, 7.0));
        let id = &document().lights[0].id;
        assert_eq!(flicker.seed, Name::new(id).as_u64() as u32, "its ID's phase");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&bytes), digest(&zone_bytes()), "presentation alone");
        type Tamper = fn(&mut Zone);
        let cases: [(&str, &str, Tamper); 4] = [
            ("darkness", "darkness", |zone| zone.presentation.fog_volumes[0].darkness = 1.5),
            ("amplitude", "flicker.amplitude", |zone| {
                flickering(zone).amplitude = -0.1;
            }),
            ("rate", "flicker.rate", |zone| flickering(zone).rate = 0.0),
            ("a rate past the most", "flicker.rate", |zone| {
                flickering(zone).rate = 31.0;
            }),
        ];
        for (what, field, tamper) in cases {
            let mut tampered = dark.clone();
            tamper(&mut tampered);
            let message = Zone::read(&tampered.to_cooked().expect("write")).expect_err(what).to_string();
            assert!(message.contains(field), "{what}: {message}");
        }
    }

    /// Version 25 bytes, as M6 W13b cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no darkness and no flicker whose bytes are those it had at this version, its fog
    /// volumes kept, and whose digest is the one it had.
    #[test]
    fn a_version_25_zone_upgrades_to_one_without_darkness_or_flicker() {
        let current = fog_zone();
        let old = v25::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 25") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 25 bytes are rewritten");
        assert_eq!(
            upgraded.as_slice(),
            current.to_cooked().expect("write").as_slice(),
            "today's very bytes, fog volumes and all"
        );
        let dark = dark_zone();
        let dropped = Zone::upgrade(&v25::write(&dark)).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert_eq!(read.presentation.fog_volumes[0].darkness.to_native(), 0.0, "no darkness");
        assert!(read.presentation.lights.iter().all(|light| light.flicker().is_none()), "no flicker");
    }
    /// A version 26 zone (before M6 V10) is refused as stale, and upgraded is today's zone without beams: today's
    /// very bytes for a zone with none, its shelter kept, and the digest it had, beams being presentation only.
    #[test]
    fn a_version_26_zone_upgrades_to_one_without_beams() {
        let current = shelter_zone();
        let old = v26::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 26") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 26 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        assert!(Zone::read(&upgraded).expect("read").presentation.shelter.is_some(), "its shelter kept");

        let mut document = document();
        for light in &mut document.lights {
            light.beam = Some(crate::beams::LightBeam { length: 1.0, ..Default::default() });
        }
        let beamed = cook(&document);
        assert!(!beamed.presentation.beams.is_empty(), "the zone has beams");
        let dropped = Zone::upgrade(&v26::write(&beamed)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.beams.is_empty(), "no beams");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&beamed.to_cooked().expect("write")), "the digest it had");
    }

    /// What a reader can't trust of a cooked zone's beams is refused by its field (M6 V10's review): a beam on a
    /// light that isn't there, two on one light, beams out of order, and one longer than its light's range.
    #[test]
    fn a_tampered_beam_is_refused() {
        type Tamper = fn(&mut Vec<CookedBeam>);
        let cases: [(&str, Tamper); 4] = [
            ("beams[0].light", |beams| beams[0].light = 999),
            ("beams[1].light", |beams| beams.insert(1, beams[0])),
            ("beams[1].light", |beams| {
                let first = beams[0];
                beams.insert(0, CookedBeam { light: first.light + 1, ..first });
            }),
            ("beams[0].length", |beams| beams[0].length = 1.0e6),
        ];
        let mut document = document();
        for light in &mut document.lights {
            light.beam = Some(crate::beams::LightBeam { length: 1.0, ..Default::default() });
        }
        let beamed = cook(&document);
        assert!(Zone::read(&beamed.to_cooked().expect("write")).is_ok(), "the untampered zone reads");
        for (expected, tamper) in cases {
            let mut tampered = beamed.clone();
            tamper(&mut tampered.presentation.beams);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(expected).to_string();
            assert!(message.contains(expected), "{expected}: {message}");
        }
    }
    /// The fireflies and the cave's dust of [`ambience_zone`], by their IDs.
    fn ambiences() -> (AssetId, AssetId, crate::Ambience, crate::Ambience) {
        let fireflies = crate::Ambience {
            effect: "fireflies".to_owned(),
            motes: 300,
            hours: Some(crate::sounds::Hours { from: 19.5, to: 5.0 }),
            shuns: vec![crate::Falling::Rain],
            reach: 12.0,
        };
        let dust = crate::Ambience {
            effect: "cave_dust".to_owned(),
            motes: 400,
            hours: None,
            shuns: Vec::new(),
            reach: 0.0,
        };
        (AssetId::from_bytes([31; 16]), AssetId::from_bytes([32; 16]), fireflies, dust)
    }

    /// [`document`] whose own ambience is fireflies, with a grotto and a cellar naming the cave's dust, an inn naming
    /// the fireflies again and a hall naming none (M6 V9).
    fn ambience_zone() -> Zone {
        let (fireflies_id, dust_id, fireflies, dust) = ambiences();
        let mut document = document();
        let volume = |name: &str, look: &str, ambience| AtmosphereVolume {
            id: name.to_owned(),
            name: name.to_owned(),
            position: [4.0, 2.0, -12.0],
            shape: ZoneShape::Sphere { radius: 3.0 },
            look: look.to_owned(),
            blend: 3.0,
            strength: 1.0,
            priority: 0,
            ambience,
        };
        document.ambience = Some(fireflies_id);
        document.volumes = vec![
            volume("grotto", "cave_day.ron", Some(dust_id)),
            volume("inn", "inn_day.ron", Some(fireflies_id)),
            volume("cellar", "cave_day.ron", Some(dust_id)),
            volume("hall", "inn_day.ron", None),
        ];
        let named: Vec<AssetId> = document.named_ambience().into_iter().map(|(_, id)| id).collect();
        assert_eq!(named, [fireflies_id, dust_id], "its own first, then the volumes', each once");
        let geometry = |ambience| ZoneGeometry {
            volume_looks: vec!["(cave text)".to_owned(), "(inn text)".to_owned()],
            ambience,
            ..geometry()
        };
        let message = document.cook(geometry(vec![fireflies.clone()])).expect_err("one short").to_string();
        assert!(message.contains("read 1 ambiences for the 2"), "{message}");
        let spoiled = crate::Ambience { motes: 0, ..dust.clone() };
        let message = document.cook(geometry(vec![fireflies.clone(), spoiled])).expect_err("bad").to_string();
        assert!(message.contains("volumes[0].ambience") && message.contains("motes"), "{message}");
        document.cook(geometry(vec![fireflies, dust])).expect("cooks")
    }

    /// A zone's ambience is presentation: it reads back as written, each kind once, its volumes by their places in
    /// the cooked atmosphere, and the digest is the one the zone has without it.
    #[test]
    fn ambience_reads_back_and_leaves_the_digest_alone() {
        let (fireflies_id, dust_id, fireflies, dust) = ambiences();
        let zone = ambience_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let ambience = read.presentation.ambience.to_native();
        assert_eq!(ambience, zone.presentation.ambience);
        let kinds: Vec<(AssetId, &crate::Ambience)> =
            ambience.kinds.iter().map(|kind| (kind.id, &kind.ambience)).collect();
        assert_eq!(kinds, [(fireflies_id, &fireflies), (dust_id, &dust)]);
        assert_eq!(ambience.zone, Some(0));
        let volumes = &zone.presentation.atmosphere.volumes;
        let named: Vec<(&str, u32)> = (ambience.volumes.iter())
            .map(|named| (volumes[named.volume as usize].name.as_str(), named.kind))
            .collect();
        assert_eq!(named.len(), 3, "the hall names none: {named:?}");
        for expected in [("grotto", 1), ("inn", 0), ("cellar", 1)] {
            assert!(named.contains(&expected), "{expected:?} in {named:?}");
        }
        assert!(
            ambience.volumes.windows(2).all(|pair| pair[0].volume < pair[1].volume),
            "by ascending place"
        );
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let mut without = zone.clone();
        without.presentation.ambience = CookedZoneAmbience::default();
        assert_eq!(digest(&bytes), digest(&without.to_cooked().expect("write")), "not the simulation's");
    }

    /// The read refuses an ambience no cook writes: a kind no one names, a volume past the zone's or out of order, a
    /// volume's kind past the kinds, a bad kind.
    #[test]
    fn the_read_refuses_an_ambience_no_cook_writes() {
        type Spoil = fn(&mut CookedZoneAmbience);
        let cases: [(Spoil, &str); 6] = [
            (|ambience| ambience.kinds[1].id = ambience.kinds[0].id, "earlier kind"),
            (
                |ambience| (ambience.zone, ambience.volumes) = (None, Vec::new()),
                "neither the zone nor a volume",
            ),
            (|ambience| ambience.volumes[0].volume = 9, "isn't one of the zone's 4 volumes"),
            (|ambience| ambience.volumes.swap(0, 1), "ascending"),
            (|ambience| ambience.volumes[0].kind = 5, "isn't one of the zone's 2"),
            (|ambience| ambience.kinds[1].ambience.reach = -1.0, "reach"),
        ];
        for (spoil, expected) in cases {
            let mut zone = ambience_zone();
            spoil(&mut zone.presentation.ambience);
            let bytes = zone.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(expected).to_string();
            assert!(message.contains(expected), "`{message}` must say `{expected}`");
        }
    }

    /// Version 27 bytes, as M6 V10 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone naming no ambience whose bytes are those it had at this version, its volumes kept, and whose
    /// digest is the one it had.
    #[test]
    fn a_version_27_zone_upgrades_to_one_without_ambience() {
        let current = shelter_zone();
        let old = v27::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 27") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 27 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let named = ambience_zone();
        let dropped = Zone::upgrade(&v27::write(&named)).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.ambience.kinds.is_empty(), "no ambience");
        assert_eq!(read.presentation.atmosphere.volumes.len(), 4, "its volumes kept");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&named.to_cooked().expect("write")), "the digest it had");
    }

    /// Version 28 bytes, as M6 V9 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone whose weather plan has no story flags' overrides, its ambience and the rest of its plan
    /// kept, and whose digest is the one it had. Versions 11 to 27 wrote the plan the same way.
    #[test]
    fn a_version_28_zone_upgrades_to_one_whose_plan_has_no_overrides() {
        let current = ambience_zone();
        let old = v28::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 28") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 28 bytes are rewritten");
        assert_eq!(
            upgraded.as_slice(),
            current.to_cooked().expect("write").as_slice(),
            "today's very bytes, ambience and all"
        );
        let planned = weather_zone();
        for (version, old) in [
            (28, v28::write(&planned)),
            (27, v27::write(&planned)),
            (23, v23::write(&planned)),
            (11, v11::write(&planned)),
        ] {
            let dropped = Zone::upgrade(&old).expect("reads").expect("rewritten");
            let read = Zone::read(&dropped).expect("read");
            let plan = read.presentation.weather_plan.as_ref().expect("the plan comes through").to_native();
            let expected = planned.presentation.weather_plan.as_ref().expect("there");
            assert!(plan.overrides.is_empty(), "version {version}: no overrides");
            assert_eq!(
                (plan.states.as_str(), plan.seed, &plan.schedule, &plan.regions),
                (expected.states.as_str(), expected.seed, &expected.schedule, &expected.regions),
                "version {version}: the rest of the plan"
            );
        }
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let dropped = Zone::upgrade(&v28::write(&planned)).expect("reads").expect("rewritten");
        assert_eq!(digest(&dropped), digest(&planned.to_cooked().expect("write")), "the digest it had");
    }

    /// The test zone with its second instance floating (M6 H5), a 2 m crate on a 3 m tether.
    fn floater_zone() -> Zone {
        let mut document = document();
        document.instances[1].floats = Some(crate::Floats { size: 2.0, tether: 3.0 });
        cook(&document)
    }

    /// Floaters are presentation: they read back by their instance's index, grow its place's bounds by their reach,
    /// name no asset, and leave the digest [`digest_pins`]'s for the same zone without them.
    #[test]
    fn floaters_read_back_grow_their_place_and_leave_the_digest_alone() {
        let zone = floater_zone();
        let bytes = zone.to_cooked().expect("write");
        let read = Zone::read(&bytes).expect("read");
        let plain_bytes = zone_bytes();
        let plain = Zone::read(&plain_bytes).expect("read");
        assert!(plain.presentation.floaters.is_empty(), "a zone floating nothing cooks none");
        let floaters: Vec<CookedFloater> = read.presentation.floaters.iter().map(|f| f.to_native()).collect();
        let index = floaters[0].instance as usize;
        assert_eq!(floaters, [CookedFloater { instance: index as u32, size: 2.0, tether: 3.0 }]);
        assert_eq!(read.presentation.instances[index].position(), [-3.0, 0.0, 70.0], "the second instance");
        assert_eq!(read.presentation.floats(index), Some(crate::Floats { size: 2.0, tether: 3.0 }));
        assert_eq!(read.presentation.floats(index + 1), None);
        let cell = |zone: &ArchivedZone| {
            let mut contents = zone.presentation.cells.iter().map(|cell| &cell.contents);
            contents.find(|contents| contents.instances().contains(&index)).expect("its cell").bounds()
        };
        let (grown, held) = (cell(read), cell(plain));
        assert!(grown.min[0] < held.min[0] - 3.0 && grown.max[1] > held.max[1] + crate::floaters::MAX_RISE);
        let colliders = colliders();
        let digest = read.simulation_digest(|_| Some(&colliders[..])).expect("digests");
        assert_eq!(digest, 0x15dc_b5da_8e03_1351, "digest_pins's: floating isn't the simulation's");
        assert_eq!(read.presentation_references(), plain.presentation_references(), "floaters name no asset");
        assert_eq!(read.references(), plain.references());
    }

    #[test]
    fn cooked_floaters_the_document_would_refuse_are_refused() {
        type Tamper = fn(&mut Vec<CookedFloater>);
        let cases: [(&str, &str, Tamper); 4] = [
            ("an instance", "instances", |floaters| floaters[0].instance = 99),
            ("an order", "out of order", |floaters| floaters.push(floaters[0])),
            ("a size", "`size`", |floaters| floaters[0].size = 0.0),
            ("a tether", "`tether`", |floaters| floaters[0].tether = f32::NAN),
        ];
        for (what, expected, tamper) in cases {
            let mut tampered = floater_zone();
            tamper(&mut tampered.presentation.floaters);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(what).to_string();
            assert!(message.contains("floater") && message.contains(expected), "{what}: {message}");
        }
    }

    /// Version 29 bytes, as M6 Y6 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone with no floaters whose bytes are those it had at this version, its weather plan's story
    /// flags' overrides kept, with the digest it had.
    #[test]
    fn a_version_29_zone_upgrades_to_one_without_floaters() {
        let current = weather_zone();
        assert!(
            !current.presentation.weather_plan.as_ref().expect("a plan").overrides.is_empty(),
            "it has beats"
        );
        let old = v29::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 29") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 29 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let floating = floater_zone();
        let dropped = Zone::upgrade(&v29::write(&floating)).expect("reads").expect("rewritten");
        assert!(Zone::read(&dropped).expect("read").presentation.floaters.is_empty(), "no floaters");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&floating.to_cooked().expect("write")), "the digest it had");
    }

    /// A zone whose air is lit in froxels (M6 V14a) reads back so, with its sun share, and its digest is the one it
    /// has without: the simulation reads none of it. A sun share past 1 is refused.
    #[test]
    fn froxels_read_back_and_leave_the_digest_alone() {
        let mut document = document();
        let air = ZoneFroxels { sun_share: 0.5 };
        document.froxels = Some(air);
        let lit = cook(&document);
        assert_eq!(lit.presentation.froxels, Some(air));
        let bytes = lit.to_cooked().expect("write");
        assert_eq!(
            Zone::read(&bytes).expect("read").presentation.froxels.as_ref().map(|air| air.to_native()),
            Some(air)
        );
        let mut tampered = lit.clone();
        tampered.presentation.froxels = Some(ZoneFroxels { sun_share: 1.5 });
        let message = Zone::read(&tampered.to_cooked().expect("write")).expect_err("refused").to_string();
        assert!(message.contains("sun_share"), "{message}");
        let unlit = cook(&ZoneDocument { froxels: None, ..document });
        assert!(unlit.presentation.froxels.is_none());
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&bytes), digest(&unlit.to_cooked().expect("write")), "not the simulation's");
    }

    /// Version 30 bytes, as M6 H5 cooked them, read for one release (cooker rule 2): `upgrade` makes them this
    /// version's, a zone whose air isn't lit in froxels, whose bytes are those it had at this version, its floaters
    /// kept, and whose digest is the one it had.
    #[test]
    fn a_version_30_zone_upgrades_to_one_without_froxels() {
        let current = floater_zone();
        let old = v30::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 30") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 30 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let mut lit = floater_zone();
        lit.presentation.froxels = Some(ZoneFroxels { sun_share: 0.5 });
        let dropped = Zone::upgrade(&v30::write(&lit)).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.froxels.is_none(), "not lit in froxels");
        assert_eq!(read.presentation.floaters.len(), 1, "its floaters kept");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&lit.to_cooked().expect("write")), "the digest it had");
    }

    /// A version 31 zone (M6 V14a's) is stale, and upgrades to today's: one with no far dressing and no far trees,
    /// whose bytes are those it had at this version, its floaters kept.
    #[test]
    fn a_version_31_zone_upgrades_to_one_without_far_dressing_or_far_trees() {
        let current = floater_zone();
        let old = v31::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 31") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 31 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let read = Zone::read(&upgraded).expect("read");
        assert!(read.presentation.far_trees.is_none(), "no far trees");
        assert_eq!(read.presentation.floaters.len(), 1, "its floaters kept");
        let mut document = document();
        document.instances[2].far = true;
        let dropped = Zone::upgrade(&v31::write(&cook(&document))).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.presentation.far.is_empty(), "no far dressing");
    }

    /// A version 32 zone (M6 W22b's) is stale, and upgrades to today's: one with no far trees, whose bytes are those
    /// it had at this version, its far dressing and floaters kept.
    #[test]
    fn a_version_32_zone_upgrades_to_one_without_far_trees() {
        let current = floater_zone();
        let old = v32::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 32") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 32 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let read = Zone::read(&upgraded).expect("read");
        assert!(read.presentation.far_trees.is_none(), "no far trees");
        assert_eq!(read.presentation.floaters.len(), 1, "its floaters kept");
        let mut document = document();
        document.instances[2].far = true;
        let kept = Zone::upgrade(&v32::write(&cook(&document))).expect("reads").expect("rewritten");
        assert_eq!(Zone::read(&kept).expect("read").presentation.far.len(), 1, "its far dressing kept");
    }

    /// [`zone`] with three props of two kinds (M7 D3b), one of each shape but the sphere, one turned over.
    fn prop_zone() -> Zone {
        let mut document = document();
        let prop = |name: &str, kind: &str, position, rotation| ZoneProp {
            name: name.to_owned(),
            kind: kind.to_owned(),
            position,
            turn: 0.0,
            rotation,
        };
        document.props = vec![
            prop("gate_crate", "../props/crate.prop.ron", [2.0, 0.4, -3.0], None),
            prop("rolling", "../props/barrel.prop.ron", [4.0, 0.3, -3.0], Some([90.0, 0.0, 0.0])),
            prop("well_crate", "../props/crate.prop.ron", [2.0, 1.2, -3.0], Some([0.0, 33.3, 0.0])),
        ];
        let kinds = vec![
            PropKind {
                mesh: MESH,
                shape: PropShape::Box { half_extents: [0.4, 0.4, 0.4] },
                mass: 24.0,
                light: false,
                friction: crate::props::FRICTION,
                restitution: 0.0,
                surface: Some("wood".to_owned()),
            },
            PropKind {
                mesh: CELL_MESH,
                shape: PropShape::Capsule { half_height: 0.2, radius: 0.3 },
                mass: 40.0,
                light: true,
                friction: 0.6,
                restitution: 0.1,
                surface: None,
            },
        ];
        document.cook(ZoneGeometry { prop_kinds: kinds, ..geometry() }).expect("cooks")
    }

    /// A zone's props (M7 D3b) read back by ascending ID with each kind written out flat, the simulation's part in
    /// its half and the mesh and surface beside it, and their meshes are among what the presentation names.
    #[test]
    fn props_cook_flat_and_read_back() {
        let zone = prop_zone();
        let bytes = zone.to_cooked().expect("writes");
        let read = Zone::read(&bytes).expect("reads");
        let props = &read.simulation.props;
        assert!(props.windows(2).all(|pair| pair[0].id < pair[1].id), "by ascending ID");
        let at = |name: &str| props.iter().position(|prop| prop.name == name).expect(name);
        let crated = &props[at("well_crate")];
        assert_eq!(crated.position(), [2.0, 1.2, -3.0]);
        assert_eq!(crated.shape(), PropShape::Box { half_extents: [0.4, 0.4, 0.4] });
        assert_eq!((crated.mass.to_native(), crated.light), (24.0, false));
        assert_eq!(crated.rotation(), crate::document::orientation(33.3, None).to_array());
        let barrel = &props[at("rolling")];
        assert_eq!(barrel.shape(), PropShape::Capsule { half_height: 0.2, radius: 0.3 });
        assert_eq!((barrel.friction.to_native(), barrel.restitution.to_native()), (0.6, 0.1));
        let looks = &read.presentation.props;
        assert_eq!(looks[at("rolling")].mesh, CELL_MESH);
        assert_eq!(looks[at("gate_crate")].surface.as_deref(), Some("wood"));
        assert!(!read.references().contains(&MESH), "a prop's mesh isn't the simulation's to load");
        let barrel_only = AssetId::from_text("aaaaaaaa-0000-4000-8000-000000000001");
        let mut named = zone.clone();
        named.presentation.props[0].mesh = barrel_only;
        let named = named.to_cooked().expect("writes");
        let named = Zone::read(&named).expect("reads");
        assert!(named.presentation_references().contains(&barrel_only), "and is the presentation's");
        assert!(
            Zone::read(&zone_bytes()).expect("reads").simulation.props.is_empty(),
            "a zone with none has none"
        );
    }

    /// [`digest_pins`] for a zone with props (M7 D3b), which only such a zone's digest writes: everything the
    /// simulation reads of one moves it, its mesh and its surface don't, and it's pinned the same way (`sapphire_zone
    /// props digest` in a job's log).
    #[test]
    fn props_move_the_digest_by_what_the_simulation_reads_and_are_pinned() {
        use std::io::Write as _;

        let colliders = colliders();
        let digest_of = |zone: &Zone| {
            let bytes = zone.to_cooked().expect("write");
            Zone::read(&bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        let digest = digest_of(&prop_zone());
        assert_ne!(digest, digest_of(&zone()), "props are in the digest");
        type Change = fn(&mut CookedProp);
        let changes: [(&str, Change); 9] = [
            ("its name", |prop| {
                prop.name.push('_');
                prop.id = Name::new(&prop.name).as_u64();
            }),
            ("its place", |prop| prop.position[2] += 0.5),
            ("its turn", |prop| prop.rotation = crate::document::orientation(5.0, None).to_array()),
            ("its size", |prop| prop.shape = PropShape::Sphere { radius: 0.5 }),
            ("its shape", |prop| prop.shape = PropShape::Capsule { half_height: 0.5, radius: 0.5 }),
            ("its mass", |prop| prop.mass += 1.0),
            ("whether it's light", |prop| prop.light = !prop.light),
            ("its friction", |prop| prop.friction += 0.1),
            ("its bounce", |prop| prop.restitution += 0.1),
        ];
        let mut found = vec![digest];
        for (what, change) in changes {
            let mut changed = prop_zone();
            change(&mut changed.simulation.props[0]);
            // Its order and its look go with its ID.
            changed.simulation.props.sort_unstable_by_key(|prop| prop.id);
            for (look, prop) in changed.presentation.props.iter_mut().zip(&changed.simulation.props) {
                look.id = prop.id;
            }
            let moved = digest_of(&changed);
            assert!(!found.contains(&moved), "{what} is in the digest");
            found.push(moved);
        }
        let mut dressed = prop_zone();
        for look in &mut dressed.presentation.props {
            look.mesh = PROBES;
            look.surface = Some("tin".to_owned());
        }
        assert_eq!(digest_of(&dressed), digest, "how one looks and sounds isn't the simulation's");
        let line = format!("sapphire_zone props digest {digest:#018x} on {}\n", std::env::consts::ARCH);
        std::io::stderr().write_all(line.as_bytes()).expect("stderr takes it");
        assert_eq!(digest, 0xe462_0cef_2575_118f, "the props digest moved; {line}");
    }

    /// A cooked zone's props are held as a cook writes them, whatever wrote the bytes, each refusal naming the prop.
    #[test]
    fn a_cooked_zones_bad_props_are_refused() {
        type Tamper = fn(&mut Zone);
        let cases: [(&str, Tamper); 12] = [
            ("out of order", |zone| zone.simulation.props.swap(0, 1)),
            ("hash", |zone| zone.simulation.props[0].id ^= 1),
            ("isn't finite", |zone| zone.simulation.props[0].position[0] = f32::NAN),
            ("isn't a turn", |zone| zone.simulation.props[0].rotation = [0.0; 4]),
            ("isn't a turn", |zone| zone.simulation.props[0].rotation[1] = f32::NAN),
            ("shape: 0 isn't", |zone| zone.simulation.props[0].shape = PropShape::Sphere { radius: 0.0 }),
            ("mass: 0.05 isn't", |zone| zone.simulation.props[0].mass = 0.05),
            ("friction: -1 isn't", |zone| zone.simulation.props[0].friction = -1.0),
            ("restitution: 1.5 isn't", |zone| zone.simulation.props[0].restitution = 1.5),
            ("its look is another's", |zone| zone.presentation.props.swap(0, 1)),
            ("2 looks for 3 props", |zone| zone.presentation.props.truncate(2)),
            ("it's empty", |zone| zone.presentation.props[0].surface = Some(String::new())),
        ];
        for (expected, tamper) in cases {
            let mut tampered = prop_zone();
            tamper(&mut tampered);
            let bytes = tampered.to_cooked().expect("write");
            let message = Zone::read(&bytes).expect_err(expected).to_string();
            assert!(message.contains("prop") && message.contains(expected), "{expected}: {message}");
        }
        let mut crowded = prop_zone();
        let one = crowded.simulation.props[0].clone();
        crowded.simulation.props = vec![one; crate::props::MAX_PROPS + 1];
        let message = Zone::read(&crowded.to_cooked().expect("write")).expect_err("a crowd").to_string();
        assert!(message.contains("129 props is more than the 128"), "{message}");
    }

    /// A version 33 zone (M6 W16c's) is stale, and upgrades to today's: one with no props, whose bytes are those it had
    /// at this version, its anchors, far dressing and far trees kept, and whose digest is the one it had.
    #[test]
    fn a_version_33_zone_upgrades_to_one_without_props() {
        let mut document = document();
        document.instances[2].far = true;
        let mut current = cook(&document);
        current.simulation.anchors = anchor_zone().simulation.anchors;
        let trees = AssetId::from_bytes([0x33; 16]);
        current.presentation.foliage = foliage_zone().presentation.foliage;
        current.presentation.far_trees = Some(trees);
        let old = v33::write(&current);
        let message = Zone::read(&old).expect_err("stale").to_string();
        assert!(message.contains("schema version 33") && message.contains("recook"), "{message}");
        let upgraded = Zone::upgrade(&old).expect("reads").expect("version 33 bytes are rewritten");
        assert_eq!(upgraded.as_slice(), current.to_cooked().expect("write").as_slice(), "today's very bytes");
        let read = Zone::read(&upgraded).expect("read");
        assert_eq!((read.simulation.anchors.len(), read.presentation.far.len()), (2, 1), "all else kept");
        assert_eq!(read.presentation.far_trees.as_ref(), Some(&trees), "its far trees too");
        let dropped = Zone::upgrade(&v33::write(&prop_zone())).expect("reads").expect("rewritten");
        let read = Zone::read(&dropped).expect("read");
        assert!(read.simulation.props.is_empty() && read.presentation.props.is_empty(), "no props");
        let colliders = colliders();
        let digest = |bytes: &[u8]| {
            Zone::read(bytes).expect("read").simulation_digest(|_| Some(&colliders[..])).expect("digests")
        };
        assert_eq!(digest(&dropped), digest(&zone().to_cooked().expect("write")), "the digest it had");
    }
}
