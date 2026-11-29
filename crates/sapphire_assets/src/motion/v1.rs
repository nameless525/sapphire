//! Version 1 of the cooked character motion (M5 C4), frozen, read for one release after version 2 (cooker
//! rule 2): the same springs, weights and cloth, with no wind. Its parts kept their layouts, so it shares
//! them; nothing writes it, and its tests read bytes the version 1 code wrote
//! (`tests/fixtures/motion_v1.smotion`), so a part that changes its layout fails them.

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;

use super::{Motion, MotionError, MotionSheet, MotionSprings};

/// The version this reads.
pub(super) const VERSION: u32 = 1;

/// [`Motion`] as version 1 wrote it, under its name.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Deserialize)]
#[type_path = "sapphire::assets"]
#[type_name = "Motion"]
pub(super) struct MotionV1 {
    pub springs: MotionSprings,
    pub feet_weight: f32,
    pub look_weight: f32,
    pub cloth: Vec<MotionSheet>,
}

impl Versioned for MotionV1 {
    const VERSION: u32 = VERSION;
}

/// Version 1 bytes as a motion of today's version, every chain's wind response 0, unchecked past the
/// archive: the caller writes and reads it back.
pub(super) fn read(bytes: &[u8]) -> Result<Motion, MotionError> {
    let archived = sapphire_serialize::access::<MotionV1>(bytes)?;
    let old = rkyv::deserialize::<MotionV1, rkyv::rancor::Error>(archived)
        .map_err(|error| MotionError::Cooked(error.into()))?;
    let MotionV1 { springs, feet_weight, look_weight, cloth } = old;
    Ok(Motion { springs, feet_weight, look_weight, cloth, wind: Vec::new() })
}

/// A motion as version 1 wrote it, for tests: `tests/fixtures/motion_v1.smotion`, the motion tests' sample (a
/// closed skirt of three chains and an open coat of two) written by version 1's own `to_cooked` before version
/// 2 (M6 Y3). Never rewritten.
#[cfg(test)]
pub(crate) fn fixture() -> sapphire_serialize::cooked::AlignedVec {
    let mut bytes = sapphire_serialize::cooked::AlignedVec::new();
    bytes.extend_from_slice(include_bytes!("../../tests/fixtures/motion_v1.smotion"));
    bytes
}
