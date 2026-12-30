//! Version 18 of the cooked zone (M6 A6), frozen, read for one release after version 19 (cooker rule 2): the
//! same halves with no grapple anchors and no sounds. Its simulation's half is the layout versions 16 to 18 all
//! wrote, so those readers share [`SimulationV18`], and its presentation's is version 19's
//! ([`PresentationV19`]).

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use super::v19::PresentationV19;
use super::{
    CookedCheckpoint, CookedExit, CookedPatrol, CookedSpawner, CookedTrigger, Zone, ZoneError, ZoneSimulation,
};
use crate::terrain::CookedTerrainField;
use crate::water::CookedWaterVolume;

/// The version this reads.
pub(super) const VERSION: u32 = 18;

/// [`Zone`] as version 18 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[type_path = "sapphire::zone"]
#[type_name = "Zone"]
pub(super) struct ZoneV18 {
    pub simulation: SimulationV18,
    pub presentation: PresentationV19,
}

impl Versioned for ZoneV18 {
    const VERSION: u32 = VERSION;
}

/// [`ZoneSimulation`] as versions 16 to 18 wrote it: no anchors.
#[derive(Clone, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
pub(super) struct SimulationV18 {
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
}

impl From<SimulationV18> for ZoneSimulation {
    fn from(old: SimulationV18) -> Self {
        let SimulationV18 {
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
            anchors: Vec::new(),
            props: Vec::new(),
        }
    }
}

/// `simulation` as versions 16 to 18 wrote it, for tests: its anchors dropped.
#[cfg(test)]
impl From<ZoneSimulation> for SimulationV18 {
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
            anchors: _,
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
        }
    }
}

/// Version 18 bytes as a zone of today's version, unchecked past the archive: the caller writes and reads it
/// back.
pub(super) fn read(bytes: &[u8]) -> Result<Zone, ZoneError> {
    let archived = sapphire_serialize::access::<ZoneV18>(bytes)?;
    let old = rkyv::deserialize::<ZoneV18, rkyv::rancor::Error>(archived)
        .map_err(|error| ZoneError::Cooked(error.into()))?;
    Ok(Zone { simulation: old.simulation.into(), presentation: old.presentation.into() })
}

/// `zone` written as version 18 would have, for tests: its anchors and sounds dropped.
#[cfg(test)]
pub(super) fn write(zone: &Zone) -> sapphire_serialize::cooked::AlignedVec {
    let Zone { simulation, presentation } = zone.clone();
    let old = ZoneV18 { simulation: simulation.into(), presentation: presentation.into() };
    sapphire_serialize::to_cooked(&old).expect("writes")
}
