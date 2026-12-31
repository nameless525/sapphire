//! Every shipped zone's simulation digest, held: a change to the zone format that moves what the simulation
//! reads of a zone that doesn't use it fails here, by the zone's name.
//!
//! The digest is taken over the document's own simulation half, cooked with an empty presentation and a
//! stand-in for each exit's pack, and each asset it references (colliders, navmesh, encounters) read as its
//! ID's bytes: those cook in their own
//! crates and their replays pin them. What this holds is the zone's own part, the part a change to this
//! crate can move. A zone whose document changes on purpose sets its line to what this prints.

use std::path::Path;

use sapphire_serialize::AssetId;
use sapphire_zone::{
    CookedAtmosphere, CookedWaterSurface, PropKind, Zone, ZoneDocument, ZoneError, ZonePresentation,
};

/// Each shipped zone's stem and its digest.
const SHIPPED: [(&str, u64); 9] = [
    ("coopers_yard", 0x476e_f2e3_f37a_28bd),
    ("editor_zone", 0x5292_74c3_7411_9c4b),
    ("lantern_ward", 0xf214_a8d9_efaa_1295),
    ("proving_ground", 0xe0b8_b6b1_e8a0_5dcc),
    ("proving_hub", 0xdeb2_2d8a_6645_871a),
    ("square", 0x6aa4_6f3d_757e_3880),
    ("square_street", 0xa7dd_8f25_a39b_ec08),
    ("town", 0x1d90_7ced_8e28_2c90),
    ("water_garden", 0x9fd0_8bf8_ae9d_a25c),
];

fn digest(stem: &str) -> u64 {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../content/zones/{stem}/{stem}.zone.ron"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let document = ZoneDocument::from_ron(&text).unwrap_or_else(|error| panic!("{stem}: {error}"));
    let folder = path.parent().expect("a zone's document is in a folder");
    let kinds: Result<Vec<PropKind>, ZoneError> = (document.prop_kinds().into_iter())
        .map(|kind| PropKind::from_ron(&std::fs::read_to_string(folder.join(kind)).expect(kind)))
        .collect();
    let (mut simulation, props) = kinds
        .and_then(|kinds| document.simulation_with(&kinds))
        .unwrap_or_else(|error| panic!("{stem}: {error}"));
    // The pack an exit leads into is the cook's to name, from the zone it leads to.
    for exit in &mut simulation.exits {
        exit.pack = "a_pack".to_owned();
    }
    // The reader takes a surface for each water body (M6 W2): the cook's, naming nothing.
    let water = simulation
        .water
        .iter()
        .map(|volume| {
            let body =
                document.water.iter().find(|body| body.name == volume.name).expect("cooked from these");
            let shore_margin = body.shore_margin;
            CookedWaterSurface {
                id: volume.id,
                material: None,
                probe: None,
                shore_margin,
                mesh: None,
                river: None,
            }
        })
        .collect();
    let zone = Zone {
        simulation,
        presentation: ZonePresentation {
            cell_size: document.grid.cell_size,
            backdrop: None,
            cells: Vec::new(),
            instances: Vec::new(),
            lights: Vec::new(),
            probes: None,
            reflections: None,
            day: None,
            rigs: None,
            splines: Vec::new(),
            sky: None,
            wind: None,
            weather: None,
            fog: None,
            water,
            rooms: Vec::new(),
            weather_plan: None,
            foliage: None,
            atmosphere: CookedAtmosphere::default(),
            terrain: None,
            wind_volumes: Vec::new(),
            surfaces: None,
            sounds: Default::default(),
            effects: Vec::new(),
            proxies: Vec::new(),
            shelter: None,
            fog_volumes: Vec::new(),
            beams: Vec::new(),
            ambience: Default::default(),
            floaters: Vec::new(),
            far: Vec::new(),
            froxels: None,
            far_trees: None,
            props,
        },
    };
    let bytes = zone.to_cooked().expect("writes");
    let ids: Vec<AssetId> = Zone::read(&bytes).expect("reads").references();
    let stand_ins: Vec<[u8; 16]> = ids.iter().map(|id| id.to_bytes()).collect();
    let read = |id: AssetId| ids.iter().position(|&held| held == id).map(|at| &stand_ins[at][..]);
    Zone::read(&bytes).expect("reads").simulation_digest(read).expect("digests")
}

#[test]
fn every_shipped_zones_simulation_digest_holds() {
    let mut moved = Vec::new();
    for (stem, pinned) in SHIPPED {
        let found = digest(stem);
        if found != pinned {
            moved.push(format!("(\"{stem}\", {found:#018x}),"));
        }
    }
    assert!(moved.is_empty(), "these zones' digests moved; if on purpose, pin them:\n{}", moved.join("\n"));
}

#[test]
fn the_list_is_every_shipped_zone() {
    let zones = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/zones");
    let mut stems = Vec::new();
    for entry in std::fs::read_dir(&zones).expect("the shipped zones") {
        let entry = entry.expect("an entry");
        if entry.file_type().expect("entry type").is_dir() {
            stems.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    stems.sort_unstable();
    let listed: Vec<&str> = SHIPPED.iter().map(|(stem, _)| *stem).collect();
    assert_eq!(stems, listed);
}
