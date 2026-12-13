//! The nature zone's floaters (M6 H5): instances that ride the water, each its own small mesh made here, since no kit
//! is under `bench/` (parametric shapes only), drawn with the zone's grounds, the crates and the boat in a plain brown
//! of their own (`TIMBER_MATERIAL`, M6 W21).
//!
//! - **The lake** ([`LILY_PADS`] lily pads clustered off its west shore, three crates and a small boat moored beyond
//!   them): what `water-floaters` shows from the shore (`--zone-walk lake_shore`), every one riding on every tier.
//! - **The river** (two crates on its lower reach, each on a tether): they drift downstream and sway across.
//! - **The coast**: a line of buoys along the sea off the shore, every [`BUOY_SPACING`] metres from the coast walk's
//!   north end to its south where the sea is deep, far more than any tier rides, so the `floaters` probe walks
//!   `nature-coast` with the tier's cap riding all the way (64 within the desktops' 256 m of cells, 32 within the
//!   phones' 128 m).
//!
//! Each is placed at its waterline over its body's rest surface. Every turn is a whole multiple of 15 degrees and
//! every place comes from integer hashes and the four operations, as the rest of the zone's.

use std::collections::BTreeMap;

use sapphire_assets::AssetId;
use sapphire_assets::material::{DistanceStylization, EnvironmentMaterial};
use sapphire_synthetic_zone::nature as simulation;
use sapphire_synthetic_zone::nature::land::{self, seed, unit};
use sapphire_zone::Floats;
use sapphire_zone::document::Instance;

use super::{PART, glb};
use crate::bench::{BenchError, Source, asset_id, document_bytes};
use crate::gltf_writer::Geometry;
use crate::material::MaterialSettings;
use crate::meta::{ImportSettings, MeshSettings};
use crate::optimize::LodSettings;
use crate::samples::noise;
use crate::samples::shapes::{cuboid, prism, sphere};
use crate::tree;

/// How many lily pads float on the lake.
pub const LILY_PADS: usize = 12;
/// Where the lily pads cluster, `(x, z)`, off the lake's west shore, and how far from there they lie, in metres.
pub const LILY_PAD_MIDDLE: [f32; 2] = [418.0, 143.0];
const LILY_PAD_REACH: f32 = 2.5;
/// The boat's mooring, `(x, z)`, past the lily pads off the lake's west shore, and the crates' places about it.
pub const BOAT: [f32; 2] = [432.0, 138.0];
const CRATES: [[f32; 2]; 3] = [[428.0, 146.0], [436.0, 145.0], [430.0, 133.0]];
/// The river's two crates, `(x, z)`, on its lower reach, each with its tether in metres.
pub const RIVER_CRATES: [([f32; 2], f32); 2] = [([400.0, 0.0], 3.0), ([392.0, -20.0], 2.0)];
/// The buoys' line, `x`, off the coast, and how far apart they lie along it, in metres.
pub const BUOY_X: f32 = 978.0;
pub const BUOY_SPACING: f32 = 4.0;
/// How deep the sea must be under a buoy, in metres: none stands on the beach.
const BUOY_DEPTH: f32 = 2.0;

/// Each mesh's file in the part's output, its one slot's ground (none: timber), and its shape.
const LILY_PAD: &str = "floaters/lily_pad.glb";
const CRATE: &str = "floaters/crate.glb";
const HULL: &str = "floaters/boat.glb";
const BUOY: &str = "floaters/buoy.glb";
/// Their one slot.
const SLOT: &str = "body";

/// The crates' and the hull's material (M6 W21), weathered timber: no ground's, so a ground's palette never turns
/// them green, and no texture, since the nearest stands 25 m from its walk.
const TIMBER_MATERIAL: &str = "materials/timber.material.ron";
/// Its linear base colour.
const TIMBER_BASE: [f32; 4] = [0.2, 0.125, 0.062, 1.0];

fn timber_material() -> EnvironmentMaterial {
    EnvironmentMaterial {
        base_color: TIMBER_BASE,
        roughness: 0.9,
        specular_clamp: 0.25,
        wrap: 0.4,
        distance: DistanceStylization { start: 30.0, end: 400.0, desaturation: tree::DESATURATION },
        ..EnvironmentMaterial::default()
    }
}

/// The floaters' meshes as sources, their slots drawn with `ground(stem)`'s material or `TIMBER_MATERIAL`'s, and
/// the instances that place them.
pub fn floaters(
    ground: &dyn Fn(&str) -> Result<AssetId, BenchError>,
) -> Result<(Vec<Source>, Vec<Instance>), BenchError> {
    let meshes: [(&str, Option<&str>, Geometry); 4] = [
        (LILY_PAD, Some("meadow"), prism(8, 0.5, 0.02)),
        (CRATE, None, cuboid([0.5, 0.5, 0.5])),
        // Six sides about Y, a corner on +Z and -Z: stretched along Z by its instance, a hull pointed at either end.
        (HULL, None, prism(6, 1.0, 0.3)),
        (BUOY, Some("snow"), sphere(0.4, 12, 8)),
    ];
    let timber = asset_id(PART, TIMBER_MATERIAL);
    let mut sources = vec![Source::asset(
        TIMBER_MATERIAL,
        document_bytes(&timber_material()),
        ImportSettings::Material(MaterialSettings::default()),
    )];
    for (path, stem, geometry) in &meshes {
        let settings = MeshSettings {
            lods: LodSettings::none(),
            materials: BTreeMap::from([(SLOT.to_owned(), stem.map_or(Ok(timber), ground)?)]),
            ..MeshSettings::default()
        };
        let name = path.trim_start_matches("floaters/").trim_end_matches(".glb");
        sources.push(Source::asset(*path, glb(name, &[(SLOT, geometry)]), ImportSettings::Gltf(settings)));
    }
    let place = |mesh: &str, at: [f32; 3], turn: f32, scale: [f32; 3], floats: Floats| Instance {
        id: String::new(),
        mesh: asset_id(PART, mesh),
        at,
        turn,
        rotation: None,
        scale,
        backdrop: false,
        colliders: Vec::new(),
        floats: Some(floats),
        far: false,
    };
    let water = simulation::WATER_HEIGHT;
    let mut instances = Vec::new();
    for index in 0..LILY_PADS {
        let roll = seed(&[0x6c69_6c79, index as u32]);
        let jitter = |salt: u32| (unit(noise::hash(roll ^ salt)) - 0.5) * 2.0 * LILY_PAD_REACH;
        let at = [LILY_PAD_MIDDLE[0] + jitter(1), water, LILY_PAD_MIDDLE[1] + jitter(2)];
        let size = 0.7 + 0.1 * (roll % 4) as f32;
        let scale = [size, 1.0, size];
        instances.push(place(LILY_PAD, at, (roll % 24) as f32 * 15.0, scale, Floats { size, tether: 0.0 }));
    }
    for (index, [x, z]) in CRATES.into_iter().enumerate() {
        let floats = Floats { size: 1.0, tether: 0.0 };
        instances.push(place(CRATE, [x, water + 0.15, z], index as f32 * 30.0, [1.0; 3], floats));
    }
    let hull = Floats { size: 4.4, tether: 0.0 };
    instances.push(place(HULL, [BOAT[0], water + 0.1, BOAT[1]], 75.0, [1.0, 1.0, 2.2], hull));
    for ([x, z], tether) in RIVER_CRATES {
        instances.push(place(CRATE, [x, water + 0.15, z], 15.0, [0.8; 3], Floats { size: 0.8, tether }));
    }
    let [_, half_z] = simulation::HALF_EXTENT;
    let buoys = (2.0 * half_z / BUOY_SPACING) as u32;
    for step in 0..=buoys {
        let z = -half_z + step as f32 * BUOY_SPACING;
        if land::height([BUOY_X, z]) > simulation::SEA_HEIGHT - BUOY_DEPTH {
            continue;
        }
        let floats = Floats { size: 0.8, tether: 0.0 };
        instances.push(place(BUOY, [BUOY_X, simulation::SEA_HEIGHT + 0.1, z], 0.0, [1.0; 3], floats));
    }
    Ok((sources, instances))
}
