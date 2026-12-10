//! The traversal course as a zone a sandbox opens (M6 W5): `sapphire_synthetic_zone::course`'s document as its code
//! builds it, cooked so its pool draws its water as any zone's body. The course has no meshes: a stage that opens it
//! about its fight (`--zone-blocks --zone-open`) draws its boxes from its colliders, the ground and the pool's
//! floor among them, and this zone brings the rest: the pool's surface (`course.water.<id>.swater`, its bed the pool
//! floor's collider, in the renderer's own water look), the twin's body and the underwater view, and a day.
//!
//! It reads nothing from `bench/`: every preset and cook generates the same two documents, the zone and its
//! colliders, whose ID [`sapphire_synthetic_zone::course::colliders_id`] already names.

use std::path::Path;

use sapphire_synthetic_zone::course as simulation;

use super::{BenchError, Preset, Source, asset_id, document_bytes};
use crate::colliders::ColliderSettings;
use crate::cook::Cook;
use crate::meta::ImportSettings;
use crate::zone::ZoneSettings;

/// This part's folder in the output (it has none under `bench/`).
pub const PART: &str = "course";
/// The zone's document, which cooks to `zone_course.spack`.
pub const ZONE: &str = "course.zone.ron";
/// Its colliders, by the path [`simulation::colliders_id`] names.
pub const COLLIDERS: &str = "course.colliders.ron";

/// The course's sources: its colliders and its zone, the same for every preset and cook.
pub fn generate(_dir: &Path, _preset: Preset, _cook: Cook) -> Result<Vec<Source>, BenchError> {
    debug_assert_eq!(asset_id(PART, COLLIDERS), simulation::colliders_id());
    let zone = simulation::document().with_place_ids();
    zone.check().map_err(|error| BenchError::Invalid {
        path: Path::new(PART).join(ZONE),
        why: format!("the zone it makes: {error}"),
    })?;
    Ok(vec![
        Source::asset(
            COLLIDERS,
            document_bytes(&simulation::colliders()),
            ImportSettings::Colliders(ColliderSettings::default()),
        ),
        Source::asset(ZONE, document_bytes(&zone), ImportSettings::Zone(ZoneSettings::default())),
    ])
}
