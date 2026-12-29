//! Version 26 of the cooked zone (M6 V3), frozen, read for one release after version 27 (cooker rule 2): the
//! same halves with no lights' beams (M6 V10).

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v28::WeatherPlanV28;
use super::v33::SimulationV33;
use super::{
    CookedInstance, CookedLight, CookedSpline, CookedZoneFoliage, PlaceContents, Zone, ZoneCell, ZoneError,
    ZonePresentation,
};
use crate::atmosphere::CookedAtmosphere;
use crate::effects::CookedEffect;
use crate::fog_volumes::CookedFogVolume;
use crate::look::{ZoneFog, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;
use crate::shelter::CookedZoneShelter;
use crate::sounds::CookedZoneSounds;
use crate::surfaces::CookedSurfaces;
use crate::terrain::CookedZoneTerrain;
use crate::water::CookedWaterSurface;
use crate::wind_volumes::CookedWindVolume;

/// The version this reads.
pub(super) const VERSION: u32 = 26;

/// [`Zone`] as version 26 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV26 {
    pub simulation: SimulationV33,
    pub presentation: PresentationV26,
}

impl Versioned for ZoneV26 {
    const VERSION: u32 = VERSION;
}

/// [`ZonePresentation`] as version 26 wrote it: no beams.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV26 {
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
}

impl From<PresentationV26> for ZonePresentation {
    fn from(old: PresentationV26) -> Self {
        let PresentationV26 {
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
            beams: Vec::new(),
            ambience: Default::default(),
            floaters: Vec::new(),
            froxels: None,
            far: Vec::new(),
            far_trees: None,
            props: Vec::new(),
        }
    }
}

/// `presentation` as version 26 wrote it, for tests: its beams dropped.
#[cfg(test)]
impl From<ZonePresentation> for PresentationV26 {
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
            beams: _,
            ambience: _,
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
        }
    }
}

/// Version 26 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV26>(bytes)?;
    let old = rkyv::deserialize::<ZoneV26, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    Ok(Zone { simulation: old.simulation.into(), presentation: old.presentation.into() })
}

/// `zone` written as version 26 would have, for tests: its beams dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    sapphire_serialize::to_cooked(&ZoneV26 {
        simulation: simulation.into(),
        presentation: presentation.into(),
    })
    .expect("writes")
}
