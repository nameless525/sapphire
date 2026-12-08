//! A zone's ambient probe grid as plain data (M6 T21b): the `.probes.ron` document's types, which name the box the
//! probes fill, how densely and with how many rays each cook bakes them, the day the bounce is baked under and the
//! meshes the grid sees (spec §5.27).
//!
//! A zone names its grid by ID ([`ZoneDocument::probes`](crate::ZoneDocument::probes)); the cooker bakes one into a
//! `.sprobe` (`sapphire_pipeline`'s `probes` module, whose docs say what each field does to the bake) and the editor
//! opens one as a document. Neither may depend on the other, so the types live here, beside the zone that names
//! them. The bake, its checks and its cache key stay in the pipeline.
//!
//! A grid's meshes are listed in it, each where its zone places it, rather than read from the zone's placements at
//! the cook: a grid sees what its author lists (the Lantern Ward's leaves its plants and small props out), and a
//! bake's key holds only what it lists. So what a zone places is listed again in its grid: a prefab that cooks a mesh
//! of its own by its ID, at its placement's `at` and `turn`, and prefabs that cook only into the zone's cells
//! (`cook: false` in their sidecars) by those cells' meshes, each the zone's sub-asset `cell/<x>/<z>`, at the origin.
//!
//! A grid's stable name is still the pipeline's, `sapphire::pipeline::ProbeGridDocument`, as every committed
//! document's envelope says, so the documents written before the move read as they did.
//!
//! ```ron
//! (
//!     type: "sapphire::pipeline::ProbeGridDocument",
//!     version: 1,
//!     data: (
//!         bounds: (min: (-24.0, -1.0, -24.0), max: (24.0, 6.0, 24.0)),
//!         spacing: (desktop: 3.0, mobile: 6.0),
//!         visibility: (desktop: L2, mobile: L1),
//!         rays: (desktop: 128, mobile: 64),
//!         surfel_rays: 32,
//!         surfel_spacing: 1.0,
//!         bounces: 2,
//!         bounce_strength: 1.0,
//!         timeline: DefaultDay,
//!         meshes: [(mesh: "a84f0b37-2d61-4e9c-b7f5-c93e16d2708a", translation: (-6.0, 0.0, -6.0), yaw: 0.0)],
//!     ),
//! )
//! ```

use bevy_reflect::Reflect;
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use serde::{Deserialize, Serialize};

/// A probe grid document (see the [module docs](self)).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::pipeline"]
#[serde(deny_unknown_fields)]
pub struct ProbeGridDocument {
    /// The world-space box the probes fill: the zone's playable space. The bake grows it a cell or two past each face
    /// that lookups of geometry inside it would come within a cell of.
    pub bounds: BakeBounds,
    /// Meters between probes, per cook: phones get fewer (spec §5.27).
    pub spacing: PerCook<f32>,
    /// The sky visibility's SH order, per cook.
    pub visibility: PerCook<ShOrder>,
    /// Rays each probe casts, per cook.
    pub rays: PerCook<u32>,
    /// Rays each surfel casts over its hemisphere.
    pub surfel_rays: u32,
    /// Meters between surfels.
    pub surfel_spacing: f32,
    /// Light bounces between surfaces: 1 is surfaces lit directly, 2 adds a bounce between them.
    pub bounces: u32,
    /// Scale on the bounce light: 1 is what the bake computes, lower keeps shade darker.
    pub bounce_strength: f32,
    /// The time of day the bounce is baked under.
    pub timeline: BakeTimeline,
    /// What the grid sees.
    pub meshes: Vec<BakeMesh>,
}

impl Versioned for ProbeGridDocument {
    /// 1: M1 W5.
    const VERSION: u32 = 1;
}

/// A world-space box, in metres.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone::probe_grid"]
#[serde(deny_unknown_fields)]
pub struct BakeBounds {
    pub min: [f32; 3],
    pub max: [f32; 3],
}

/// A value per cook: the desktop's and the phones'.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone::probe_grid"]
#[serde(deny_unknown_fields)]
pub struct PerCook<T> {
    pub desktop: T,
    pub mobile: T,
}

/// How many SH bands sky visibility keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone::probe_grid"]
pub enum ShOrder {
    /// 4 coefficients: the direction the sky is open toward and how much.
    L1,
    /// 9: also the shape of the opening (a slot of sky between two walls, a window).
    L2,
}

impl ShOrder {
    /// How many coefficients a probe keeps a channel.
    #[must_use]
    pub const fn coefficients(self) -> u32 {
        match self {
            Self::L1 => 4,
            Self::L2 => 9,
        }
    }
}

/// The time of day a grid's bounce is baked under.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone::probe_grid"]
pub enum BakeTimeline {
    /// `sapphire_world`'s default day, every key of it: what a zone naming no `day` runs on.
    DefaultDay,
    /// A time-of-day document, from this document's directory: the day its zone runs on (M3 C1).
    Document(String),
}

/// A mesh the grid sees, placed in the zone: turned about +Y, then moved.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::zone::probe_grid"]
#[serde(deny_unknown_fields)]
pub struct BakeMesh {
    /// A mesh, or a prefab, which cooks to one.
    pub mesh: AssetId,
    /// Meters.
    #[serde(default)]
    pub translation: [f32; 3],
    /// A turn about +Y, in degrees, before the translation.
    #[serde(default)]
    pub yaw: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid written before the move reads as it did: its envelope names the pipeline's type, and every field
    /// the shipped grids spell reads into the same values.
    #[test]
    fn a_grid_reads_by_its_old_name() {
        let text = r#"(
    type: "sapphire::pipeline::ProbeGridDocument",
    version: 1,
    data: (
        bounds: (min: (-24.0, -1.0, -24.0), max: (24.0, 6.0, 24.0)),
        spacing: (desktop: 3.0, mobile: 6.0),
        visibility: (desktop: L2, mobile: L1),
        rays: (desktop: 128, mobile: 64),
        surfel_rays: 32,
        surfel_spacing: 1.0,
        bounces: 2,
        bounce_strength: 1.0,
        timeline: Document("hub_day.ron"),
        meshes: [(mesh: "a84f0b37-2d61-4e9c-b7f5-c93e16d2708a", translation: (-6.0, 0.0, -6.0))],
    ),
)"#;
        let grid: ProbeGridDocument = sapphire_serialize::from_ron(text).expect("reads");
        assert_eq!(grid.visibility, PerCook { desktop: ShOrder::L2, mobile: ShOrder::L1 });
        assert_eq!(grid.timeline, BakeTimeline::Document("hub_day.ron".to_owned()));
        assert_eq!(grid.meshes[0].yaw, 0.0, "a yaw left out is none");
        assert_eq!(
            sapphire_reflect::stable_name::<ProbeGridDocument>(),
            "sapphire::pipeline::ProbeGridDocument"
        );
        let written = sapphire_serialize::to_ron(&grid).expect("writes");
        assert_eq!(sapphire_serialize::from_ron::<ProbeGridDocument>(&written).expect("reads back"), grid);
        let unknown = text.replace("bounces: 2,", "bounces: 2, glow: 1.0,");
        assert!(
            sapphire_serialize::from_ron::<ProbeGridDocument>(&unknown).is_err(),
            "unknown fields refused"
        );
    }
}
