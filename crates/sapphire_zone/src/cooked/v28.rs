//! Version 28 of the cooked zone (M6 V9), frozen, read for one release after version 29 (cooker rule 2): the
//! same halves, its weather plan with no story flags' overrides (M6 Y6). Versions 11 to 27 wrote the plan the
//! same way, so their readers take [`WeatherPlanV28`] too.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v33::SimulationV33;
use super::{
    CookedInstance, CookedLight, CookedSpline, CookedZoneFoliage, PlaceContents, Zone, ZoneCell, ZoneError,
    ZonePresentation,
};
use crate::ambience::CookedZoneAmbience;
use crate::atmosphere::CookedAtmosphere;
use crate::beams::CookedBeam;
use crate::effects::CookedEffect;
use crate::fog_volumes::CookedFogVolume;
use crate::look::{ZoneFog, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;
use crate::shelter::CookedZoneShelter;
use crate::sounds::CookedZoneSounds;
use crate::surfaces::CookedSurfaces;
use crate::terrain::CookedZoneTerrain;
use crate::water::CookedWaterSurface;
use crate::weather::{CookedWeatherPlan, CookedWeatherRegion, WeatherSlot};
use crate::wind_volumes::CookedWindVolume;

/// The version this reads.
pub(super) const VERSION: u32 = 28;

/// [`Zone`] as version 28 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV28 {
    pub simulation: SimulationV33,
    pub presentation: PresentationV28,
}

impl Versioned for ZoneV28 {
    const VERSION: u32 = VERSION;
}

/// [`CookedWeatherPlan`] as versions 11 to 28 wrote it: no story flags' overrides.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct WeatherPlanV28 {
    pub states: String,
    pub seed: u32,
    pub schedule: Vec<WeatherSlot>,
    pub regions: Vec<CookedWeatherRegion>,
}

impl From<WeatherPlanV28> for CookedWeatherPlan {
    fn from(old: WeatherPlanV28) -> Self {
        let WeatherPlanV28 { states, seed, schedule, regions } = old;
        Self { states, seed, schedule, regions, overrides: Vec::new() }
    }
}

/// `plan` as versions 11 to 28 wrote it, for tests: its overrides dropped.
#[cfg(test)]
impl From<CookedWeatherPlan> for WeatherPlanV28 {
    fn from(plan: CookedWeatherPlan) -> Self {
        let CookedWeatherPlan { states, seed, schedule, regions, overrides: _ } = plan;
        Self { states, seed, schedule, regions }
    }
}

/// [`ZonePresentation`] as version 28 wrote it: its weather plan with no overrides.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV28 {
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
    pub water: Vec<CookedWaterSurface>,
    pub rooms: Vec<CookedRoom>,
    pub weather_plan: Option<WeatherPlanV28>,
    pub foliage: Option<CookedZoneFoliage>,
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
}

impl From<PresentationV28> for ZonePresentation {
    fn from(old: PresentationV28) -> Self {
        let PresentationV28 {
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
            water,
            rooms,
            weather_plan: weather_plan.map(Into::into),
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
            floaters: Vec::new(),
            froxels: None,
            far: Vec::new(),
            far_trees: None,
            props: Vec::new(),
        }
    }
}

/// `presentation` as version 28 wrote it, for tests: its weather plan's overrides dropped.
#[cfg(test)]
impl From<ZonePresentation> for PresentationV28 {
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
            floaters: _,
            froxels: _,
            far: _,
            far_trees: _,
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
            water,
            rooms,
            weather_plan: weather_plan.map(Into::into),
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
        }
    }
}

/// Version 28 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV28>(bytes)?;
    let old = rkyv::deserialize::<ZoneV28, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    Ok(Zone { simulation: old.simulation.into(), presentation: old.presentation.into() })
}

/// `zone` written as version 28 would have, for tests: its weather plan's overrides dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    sapphire_serialize::to_cooked(&ZoneV28 {
        simulation: simulation.into(),
        presentation: presentation.into(),
    })
    .expect("writes")
}
