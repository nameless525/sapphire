//! Version 12 of the cooked zone (M6 G1a), frozen, read for one release after version 13 (cooker rule 2): the
//! same halves with no atmosphere volumes. The simulation's half and every part kept their layout, so it shares
//! them.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v13::{self, SurfaceV13};
use super::v15::SimulationV15;
use super::v25::LightV25;
use super::v28::WeatherPlanV28;
use super::{
    CookedInstance, CookedSpline, CookedZoneFoliage, PlaceContents, Zone, ZoneCell, ZoneError,
    ZonePresentation,
};
use crate::atmosphere::CookedAtmosphere;
use crate::look::{ZoneFog, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;

/// The version this reads.
pub(super) const VERSION: u32 = 12;

/// [`Zone`] as version 12 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV12 {
    pub simulation: SimulationV15,
    pub presentation: PresentationV12,
}

impl Versioned for ZoneV12 {
    const VERSION: u32 = VERSION;
}

#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV12 {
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
    pub water: Vec<SurfaceV13>,
    pub rooms: Vec<CookedRoom>,
    pub weather_plan: Option<WeatherPlanV28>,
    pub foliage: Option<CookedZoneFoliage>,
}

/// Version 12 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV12>(bytes)?;
    let old = rkyv::deserialize::<ZoneV12, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    let PresentationV12 {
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
            water: v13::surfaces(water),
            rooms,
            weather_plan: weather_plan.map(Into::into),
            foliage,
            atmosphere: CookedAtmosphere::default(),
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

/// `zone` written as version 12 would have, for tests: its atmosphere volumes and surfaces' meshes dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    let old = ZoneV12 {
        simulation: simulation.into(),
        presentation: PresentationV12 {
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
            water: v13::old_surfaces(presentation.water),
            rooms: presentation.rooms,
            weather_plan: presentation.weather_plan.map(Into::into),
            foliage: presentation.foliage,
        },
    };
    sapphire_serialize::to_cooked(&old).expect("writes")
}
