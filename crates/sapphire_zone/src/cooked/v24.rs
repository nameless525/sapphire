//! Version 24 of the cooked zone (M6 V2), frozen, read for one release after version 25 (cooker rule 2): the
//! same halves with surfaces that name no terrain layer's kind (M6 W13b's `layers`), and with its lights and fog
//! volumes as version 25 wrote them ([`LightV25`], [`FogVolumeV25`]). Versions 18 to 23 wrote the same surfaces,
//! so their readers share [`SurfacesV24`].

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v25::{FogVolumeV25, LightV25};
use super::v28::WeatherPlanV28;
use super::v33::SimulationV33;
use super::{
    CookedInstance, CookedSpline, CookedZoneFoliage, PlaceContents, Zone, ZoneCell, ZoneError,
    ZonePresentation,
};
use crate::atmosphere::CookedAtmosphere;
use crate::effects::CookedEffect;
use crate::look::{ZoneFog, ZoneWeather, ZoneWind};
use crate::rooms::CookedRoom;
use crate::shelter::CookedZoneShelter;
use crate::sounds::CookedZoneSounds;
use crate::surfaces::{CookedColliderSurface, CookedSurfaceKind, CookedSurfaces};
use crate::terrain::CookedZoneTerrain;
use crate::water::CookedWaterSurface;
use crate::wind_volumes::CookedWindVolume;

/// The version this reads.
pub(super) const VERSION: u32 = 24;

/// [`Zone`] as version 24 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV24 {
    pub simulation: SimulationV33,
    pub presentation: PresentationV24,
}

impl Versioned for ZoneV24 {
    const VERSION: u32 = VERSION;
}

/// [`CookedSurfaces`] as versions 18 to 24 wrote them: no terrain layer's kind.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct SurfacesV24 {
    pub kinds: Vec<CookedSurfaceKind>,
    pub colliders: Vec<CookedColliderSurface>,
    pub terrain: Option<u8>,
}

impl From<SurfacesV24> for CookedSurfaces {
    fn from(old: SurfacesV24) -> Self {
        let SurfacesV24 { kinds, colliders, terrain } = old;
        Self { kinds, colliders, terrain, layers: Vec::new() }
    }
}

/// `surfaces` as versions 18 to 24 wrote them, for tests: its layers' kinds dropped.
#[cfg(test)]
impl From<CookedSurfaces> for SurfacesV24 {
    fn from(surfaces: CookedSurfaces) -> Self {
        let CookedSurfaces { kinds, colliders, terrain, layers: _ } = surfaces;
        Self { kinds, colliders, terrain }
    }
}

/// [`ZonePresentation`] as version 24 wrote it: surfaces with no layers' kinds.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct PresentationV24 {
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
    pub surfaces: Option<SurfacesV24>,
    pub sounds: CookedZoneSounds,
    pub effects: Vec<CookedEffect>,
    pub proxies: Vec<Option<AssetId>>,
    pub shelter: Option<CookedZoneShelter>,
    pub fog_volumes: Vec<FogVolumeV25>,
}

impl From<PresentationV24> for ZonePresentation {
    fn from(old: PresentationV24) -> Self {
        let PresentationV24 {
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
            surfaces: surfaces.map(Into::into),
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

/// `presentation` as version 24 wrote it, for tests: its layers' kinds dropped.
#[cfg(test)]
impl From<ZonePresentation> for PresentationV24 {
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
            surfaces: surfaces.map(Into::into),
            sounds,
            effects,
            proxies,
            shelter,
            fog_volumes: fog_volumes.into_iter().map(Into::into).collect(),
        }
    }
}

/// Version 24 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV24>(bytes)?;
    let old = rkyv::deserialize::<ZoneV24, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    Ok(Zone { simulation: old.simulation.into(), presentation: old.presentation.into() })
}

/// `zone` written as version 24 would have, for tests: its layers' kinds dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    sapphire_serialize::to_cooked(&ZoneV24 {
        simulation: simulation.into(),
        presentation: presentation.into(),
    })
    .expect("writes")
}
