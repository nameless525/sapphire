//! Version 33 of the cooked zone (M6 W16c), frozen, read for one release after version 34 (cooker rule 2): the
//! same halves with no props (M7 D3b). Its simulation's half is the layout versions 19 to 33 all wrote, so those
//! readers share [`SimulationV33`].

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::{
    CookedCheckpoint, CookedExit, CookedInstance, CookedLight, CookedPatrol, CookedSpawner, CookedSpline,
    CookedTrigger, CookedZoneFoliage, PlaceContents, Zone, ZoneCell, ZoneError, ZonePresentation,
    ZoneSimulation,
};
use crate::ambience::CookedZoneAmbience;
use crate::anchors::CookedAnchor;
use crate::atmosphere::CookedAtmosphere;
use crate::beams::CookedBeam;
use crate::effects::CookedEffect;
use crate::floaters::CookedFloater;
use crate::fog_volumes::CookedFogVolume;
use crate::look::{ZoneFog, ZoneFroxels, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;
use crate::shelter::CookedZoneShelter;
use crate::sounds::CookedZoneSounds;
use crate::surfaces::CookedSurfaces;
use crate::terrain::{CookedTerrainField, CookedZoneTerrain};
use crate::water::{CookedWaterSurface, CookedWaterVolume};
use crate::weather::CookedWeatherPlan;
use crate::wind_volumes::CookedWindVolume;

/// The version this reads.
pub(super) const VERSION: u32 = 33;

/// [`Zone`] as version 33 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV33 {
    pub simulation: SimulationV33,
    pub presentation: PresentationV33,
}

impl Versioned for ZoneV33 {
    const VERSION: u32 = VERSION;
}

/// [`ZoneSimulation`] as versions 19 to 33 wrote it: no props.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct SimulationV33 {
    pub colliders: Option<AssetId>,
    pub spawners: Vec<CookedSpawner>,
    pub patrols: Vec<CookedPatrol>,
    pub triggers: Vec<CookedTrigger>,
    pub checkpoints: Vec<CookedCheckpoint>,
    pub navigation: Option<AssetId>,
    pub encounters: Vec<AssetId>,
    pub exits: Vec<CookedExit>,
    pub water: Vec<CookedWaterVolume>,
    pub terrain: Option<CookedTerrainField>,
    pub anchors: Vec<CookedAnchor>,
}

impl From<SimulationV33> for ZoneSimulation {
    fn from(old: SimulationV33) -> Self {
        let SimulationV33 {
            colliders,
            spawners,
            patrols,
            triggers,
            checkpoints,
            navigation,
            encounters,
            exits,
            water,
            terrain,
            anchors,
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
            terrain,
            anchors,
            props: Vec::new(),
        }
    }
}

/// `simulation` as versions 19 to 33 wrote it, for tests: its props dropped.
#[cfg(test)]
impl From<ZoneSimulation> for SimulationV33 {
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
            terrain,
            anchors,
            props: _,
        } = simulation;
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
            terrain,
            anchors,
        }
    }
}

/// [`ZonePresentation`] as version 33 wrote it: no props.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV33 {
    pub cell_size: f32,
    pub backdrop: Option<PlaceContents>,
    pub cells: Vec<ZoneCell>,
    pub instances: Vec<CookedInstance>,
    pub lights: Vec<CookedLight>,
    pub probes: Option<AssetId>,
    pub reflections: Option<AssetId>,
    pub day: Option<String>,
    pub rigs: Option<String>,
    pub splines: Vec<CookedSpline>,
    pub sky: Option<AssetId>,
    pub wind: Option<ZoneWind>,
    pub weather: Option<ZoneWeather>,
    pub fog: Option<ZoneFog>,
    pub froxels: Option<ZoneFroxels>,
    pub water: Vec<CookedWaterSurface>,
    pub rooms: Vec<CookedRoom>,
    pub weather_plan: Option<CookedWeatherPlan>,
    pub foliage: Option<CookedZoneFoliage>,
    pub far_trees: Option<AssetId>,
    pub atmosphere: CookedAtmosphere,
    pub terrain: Option<CookedZoneTerrain>,
    pub wind_volumes: Vec<CookedWindVolume>,
    pub surfaces: Option<CookedSurfaces>,
    pub sounds: CookedZoneSounds,
    pub effects: Vec<CookedEffect>,
    pub proxies: Vec<Option<AssetId>>,
    pub shelter: Option<CookedZoneShelter>,
    pub fog_volumes: Vec<CookedFogVolume>,
    pub beams: Vec<CookedBeam>,
    pub ambience: CookedZoneAmbience,
    pub floaters: Vec<CookedFloater>,
    pub far: Vec<u32>,
}

impl From<PresentationV33> for ZonePresentation {
    fn from(old: PresentationV33) -> Self {
        let PresentationV33 {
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
            froxels,
            water,
            rooms,
            weather_plan,
            foliage,
            atmosphere,
            terrain,
            wind_volumes,
            surfaces,
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes,
            beams,
            ambience,
            floaters,
            far,
            far_trees,
        } = old;
        Self {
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
            froxels,
            water,
            rooms,
            weather_plan,
            foliage,
            atmosphere,
            terrain,
            wind_volumes,
            surfaces,
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes,
            beams,
            ambience,
            floaters,
            far,
            far_trees,
            props: Vec::new(),
        }
    }
}

/// `presentation` as version 33 wrote it, for tests: its props dropped.
#[cfg(test)]
impl From<ZonePresentation> for PresentationV33 {
    fn from(presentation: ZonePresentation) -> Self {
        let ZonePresentation {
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
            froxels,
            water,
            rooms,
            weather_plan,
            foliage,
            atmosphere,
            terrain,
            wind_volumes,
            surfaces,
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes,
            beams,
            ambience,
            floaters,
            far,
            far_trees,
            props: _,
        } = presentation;
        Self {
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
            froxels,
            water,
            rooms,
            weather_plan,
            foliage,
            atmosphere,
            terrain,
            wind_volumes,
            surfaces,
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes,
            beams,
            ambience,
            floaters,
            far,
            far_trees,
        }
    }
}

/// Version 33 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV33>(bytes)?;
    let old = rkyv::deserialize::<ZoneV33, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    Ok(Zone { simulation: old.simulation.into(), presentation: old.presentation.into() })
}

/// `zone` written as version 33 would have, for tests: its props dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    sapphire_serialize::to_cooked(&ZoneV33 {
        simulation: simulation.into(),
        presentation: presentation.into(),
    })
    .expect("writes")
}
