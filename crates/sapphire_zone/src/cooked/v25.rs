//! Version 25 of the cooked zone (M6 W13b), frozen, read for one release after version 26 (cooker rule 2): the
//! same halves with no darkness on its fog volumes and no flicker on its lights. Its light is the layout versions
//! 8 to 25 all wrote, so their readers share [`LightV25`], and its fog volume the one 24 and 25 wrote.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v28::WeatherPlanV28;
use super::v33::SimulationV33;
use super::{
    CookedInstance, CookedLight, CookedLightShape, CookedSpline, CookedZoneFoliage, PlaceContents, Zone,
    ZoneCell, ZoneError, ZonePresentation,
};
use crate::atmosphere::CookedAtmosphere;
use crate::effects::CookedEffect;
use crate::fog_volumes::CookedFogVolume;
use crate::look::{ZoneFog, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;
use crate::shape::ZoneShape;
use crate::shelter::CookedZoneShelter;
use crate::sounds::CookedZoneSounds;
use crate::surfaces::CookedSurfaces;
use crate::terrain::CookedZoneTerrain;
use crate::water::CookedWaterSurface;
use crate::wind_volumes::CookedWindVolume;

/// The version this reads.
pub(super) const VERSION: u32 = 25;

/// [`Zone`] as version 25 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV25 {
    pub simulation: SimulationV33,
    pub presentation: PresentationV25,
}

impl Versioned for ZoneV25 {
    const VERSION: u32 = VERSION;
}

/// [`CookedLight`] as versions 8 to 25 wrote it: no flicker.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct LightV25 {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub intensity: f32,
    pub range: f32,
    pub shape: CookedLightShape,
    pub at_night: bool,
}

impl From<LightV25> for CookedLight {
    fn from(old: LightV25) -> Self {
        let LightV25 { position, color, intensity, range, shape, at_night } = old;
        Self { position, color, intensity, range, shape, at_night, flicker: None }
    }
}

/// `light` as versions 8 to 25 wrote it, for tests: its flicker dropped.
#[cfg(test)]
impl From<CookedLight> for LightV25 {
    fn from(light: CookedLight) -> Self {
        let CookedLight { position, color, intensity, range, shape, at_night, flicker: _ } = light;
        Self { position, color, intensity, range, shape, at_night }
    }
}

/// [`CookedFogVolume`] as versions 24 and 25 wrote it: no darkness.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct FogVolumeV25 {
    pub id: u64,
    pub name: String,
    pub position: [f32; 3],
    pub shape: ZoneShape,
    pub density: f32,
    pub color: Option<[f32; 3]>,
    pub falloff: f32,
    pub edge: f32,
}

impl From<FogVolumeV25> for CookedFogVolume {
    fn from(old: FogVolumeV25) -> Self {
        let FogVolumeV25 { id, name, position, shape, density, color, falloff, edge } = old;
        Self { id, name, position, shape, density, color, falloff, edge, darkness: 0.0 }
    }
}

/// `volume` as version 25 wrote it, for tests: its darkness dropped.
#[cfg(test)]
impl From<CookedFogVolume> for FogVolumeV25 {
    fn from(volume: CookedFogVolume) -> Self {
        let CookedFogVolume { id, name, position, shape, density, color, falloff, edge, darkness: _ } =
            volume;
        Self { id, name, position, shape, density, color, falloff, edge }
    }
}

/// [`ZonePresentation`] as version 25 wrote it: its lights without flicker and its fog volumes without darkness.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV25 {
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
    pub terrain: Option<CookedZoneTerrain>,
    pub wind_volumes: Vec<CookedWindVolume>,
    pub surfaces: Option<CookedSurfaces>,
    pub sounds: CookedZoneSounds,
    pub effects: Vec<CookedEffect>,
    pub proxies: Vec<Option<AssetId>>,
    pub shelter: Option<CookedZoneShelter>,
    pub fog_volumes: Vec<FogVolumeV25>,
}

impl From<PresentationV25> for ZonePresentation {
    fn from(old: PresentationV25) -> Self {
        let PresentationV25 {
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
            terrain,
            wind_volumes,
            surfaces,
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes: fog_volumes.into_iter().map(Into::into).collect(),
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

/// `presentation` as version 25 wrote it, for tests: its lights' flicker and its fog volumes' darkness dropped.
#[cfg(test)]
impl From<ZonePresentation> for PresentationV25 {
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
            terrain,
            wind_volumes,
            surfaces,
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes: fog_volumes.into_iter().map(Into::into).collect(),
        }
    }
}

/// Version 25 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV25>(bytes)?;
    let old = rkyv::deserialize::<ZoneV25, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    Ok(Zone { simulation: old.simulation.into(), presentation: old.presentation.into() })
}

/// `zone` written as version 25 would have, for tests: its lights' flicker and its fog volumes' darkness dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    sapphire_serialize::to_cooked(&ZoneV25 {
        simulation: simulation.into(),
        presentation: presentation.into(),
    })
    .expect("writes")
}
