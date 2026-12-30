//! Version 15 of the cooked zone (M6 H3a), frozen, read for one release after version 16 (cooker rule 2): the
//! same halves with no terrain. Its simulation's half is the layout versions 9 to 15 all wrote, so those readers
//! share [`SimulationV15`]; every other part kept its layout.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v25::LightV25;
use super::v28::WeatherPlanV28;
use super::{
    CookedCheckpoint, CookedExit, CookedInstance, CookedPatrol, CookedSpawner, CookedSpline, CookedTrigger,
    CookedZoneFoliage, PlaceContents, Zone, ZoneCell, ZoneError, ZonePresentation, ZoneSimulation,
};
use crate::atmosphere::CookedAtmosphere;
use crate::look::{ZoneFog, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;
use crate::water::{CookedWaterSurface, CookedWaterVolume};

/// The version this reads.
pub(super) const VERSION: u32 = 15;

/// [`Zone`] as version 15 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV15 {
    pub simulation: SimulationV15,
    pub presentation: PresentationV15,
}

impl Versioned for ZoneV15 {
    const VERSION: u32 = VERSION;
}

/// [`ZoneSimulation`] as versions 9 to 15 wrote it: no terrain.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct SimulationV15 {
    pub colliders: Option<AssetId>,
    pub spawners: Vec<CookedSpawner>,
    pub patrols: Vec<CookedPatrol>,
    pub triggers: Vec<CookedTrigger>,
    pub checkpoints: Vec<CookedCheckpoint>,
    pub navigation: Option<AssetId>,
    pub encounters: Vec<AssetId>,
    pub exits: Vec<CookedExit>,
    pub water: Vec<CookedWaterVolume>,
}

impl From<SimulationV15> for ZoneSimulation {
    fn from(old: SimulationV15) -> Self {
        let SimulationV15 {
            colliders,
            spawners,
            patrols,
            triggers,
            checkpoints,
            navigation,
            encounters,
            exits,
            water,
        } = old;
        Self {
            colliders,
            spawners,
            patrols,
            triggers,
            checkpoints,
            navigation,
            encounters,
            exits,
            water,
            terrain: None,
            anchors: Vec::new(),
            props: Vec::new(),
        }
    }
}

/// `simulation` as versions 9 to 15 wrote it, for tests: its terrain dropped.
#[cfg(test)]
impl From<ZoneSimulation> for SimulationV15 {
    fn from(simulation: ZoneSimulation) -> Self {
        let ZoneSimulation {
            colliders,
            spawners,
            patrols,
            triggers,
            checkpoints,
            navigation,
            encounters,
            exits,
            water,
            ..
        } = simulation;
        Self { colliders, spawners, patrols, triggers, checkpoints, navigation, encounters, exits, water }
    }
}

#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV15 {
    pub cell_size: f32,
    pub backdrop: Option<PlaceContents>,
    pub cells: Vec<ZoneCell>,
    pub instances: Vec<CookedInstance>,
    pub lights: Vec<LightV25>,
    pub probes: Option<AssetId>,
    pub reflections: Option<AssetId>,
    pub day: Option<String>,
    pub rigs: Option<String>,
    pub splines: Vec<CookedSpline>,
    pub sky: Option<AssetId>,
    pub wind: Option<ZoneWind>,
    pub weather: Option<ZoneWeather>,
    pub fog: Option<ZoneFog>,
    pub water: Vec<CookedWaterSurface>,
    pub rooms: Vec<CookedRoom>,
    pub weather_plan: Option<WeatherPlanV28>,
    pub foliage: Option<CookedZoneFoliage>,
    pub atmosphere: CookedAtmosphere,
}

/// Version 15 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV15>(bytes)?;
    let old = rkyv::deserialize::<ZoneV15, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    let PresentationV15 {
        cell_size,
        backdrop,
        cells,
        instances,
        lights,
        probes,
        reflections,
        day,
        rigs,
        splines,
        sky,
        wind,
        weather,
        fog,
        water,
        rooms,
        weather_plan,
        foliage,
        atmosphere,
    } = old.presentation;
    Ok(Zone {
        simulation: old.simulation.into(),
        presentation: ZonePresentation {
            cell_size,
            backdrop,
            cells,
            instances,
            lights: lights.into_iter().map(Into::into).collect(),
            probes,
            reflections,
            day,
            rigs,
            splines,
            sky,
            wind,
            weather,
            fog,
            water,
            rooms,
            weather_plan: weather_plan.map(Into::into),
            foliage,
            atmosphere,
            terrain: None,
            wind_volumes: Vec::new(),
            surfaces: None,
            sounds: crate::sounds::CookedZoneSounds::default(),
            effects: Vec::new(),
            proxies: Vec::new(),
            shelter: None,
            fog_volumes: Vec::new(),
            beams: Vec::new(),
            ambience: Default::default(),
            floaters: Vec::new(),
            froxels: None,
            far: Vec::new(),
            far_trees: None,
            props: Vec::new(),
        },
    })
}

/// `zone` written as version 15 would have, for tests: its terrain dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    let old = ZoneV15 {
        simulation: simulation.into(),
        presentation: PresentationV15 {
            cell_size: presentation.cell_size,
            backdrop: presentation.backdrop,
            cells: presentation.cells,
            instances: presentation.instances,
            lights: presentation.lights.into_iter().map(Into::into).collect(),
            probes: presentation.probes,
            reflections: presentation.reflections,
            day: presentation.day,
            rigs: presentation.rigs,
            splines: presentation.splines,
            sky: presentation.sky,
            wind: presentation.wind,
            weather: presentation.weather,
            fog: presentation.fog,
            water: presentation.water,
            rooms: presentation.rooms,
            weather_plan: presentation.weather_plan.map(Into::into),
            foliage: presentation.foliage,
            atmosphere: presentation.atmosphere,
        },
    };
    sapphire_serialize::to_cooked(&old).expect("writes")
}
