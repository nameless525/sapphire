//! Original proving hub archives from the history of
//! `crates/sapphire_gameplay/baked/zones/proving_hub.szone`, one per legacy schema.
//! Every supported cook must preserve the same simulation through upgrade.

use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::{AlignedVec, schema_version};
use sapphire_zone::Zone;

const ARCHIVES: &[(u32, &[u8])] = &[
    (8, include_bytes!("../testdata/proving_hub.v8.szone")),
    (9, include_bytes!("../testdata/proving_hub.v9.szone")),
    (10, include_bytes!("../testdata/proving_hub.v10.szone")),
    (11, include_bytes!("../testdata/proving_hub.v11.szone")),
    (12, include_bytes!("../testdata/proving_hub.v12.szone")),
    (13, include_bytes!("../testdata/proving_hub.v13.szone")),
    (14, include_bytes!("../testdata/proving_hub.v14.szone")),
    (15, include_bytes!("../testdata/proving_hub.v15.szone")),
    (16, include_bytes!("../testdata/proving_hub.v16.szone")),
    (17, include_bytes!("../testdata/proving_hub.v17.szone")),
    (18, include_bytes!("../testdata/proving_hub.v18.szone")),
    (19, include_bytes!("../testdata/proving_hub.v19.szone")),
    (20, include_bytes!("../testdata/proving_hub.v20.szone")),
    (21, include_bytes!("../testdata/proving_hub.v21.szone")),
    (22, include_bytes!("../testdata/proving_hub.v22.szone")),
    (23, include_bytes!("../testdata/proving_hub.v23.szone")),
    (24, include_bytes!("../testdata/proving_hub.v24.szone")),
    (25, include_bytes!("../testdata/proving_hub.v25.szone")),
    (26, include_bytes!("../testdata/proving_hub.v26.szone")),
    (27, include_bytes!("../testdata/proving_hub.v27.szone")),
    (28, include_bytes!("../testdata/proving_hub.v28.szone")),
    (29, include_bytes!("../testdata/proving_hub.v29.szone")),
    (30, include_bytes!("../testdata/proving_hub.v30.szone")),
    (31, include_bytes!("../testdata/proving_hub.v31.szone")),
    (32, include_bytes!("../testdata/proving_hub.v32.szone")),
    (33, include_bytes!("../testdata/proving_hub.v33.szone")),
];

#[test]
fn every_legacy_cook_preserves_the_proving_hub() {
    for &(version, archive) in ARCHIVES {
        check_hub(version, archive);
    }
}

fn check_hub(version: u32, archive: &[u8]) {
    let mut old: AlignedVec = AlignedVec::new();
    old.extend_from_slice(archive);
    assert_eq!(schema_version::<Zone>(&old).expect("a zone's header"), version);
    let message = Zone::read(&old).expect_err("stale in place").to_string();
    assert!(message.contains("recook"), "{message}");

    let upgraded = Zone::upgrade(&old)
        .unwrap_or_else(|error| panic!("v{version}: {error}"))
        .expect("rewritten at this version");
    let zone = Zone::read(&upgraded).expect("reads in place");
    assert!(zone.simulation.water.is_empty() && zone.presentation.water.is_empty());
    assert!(zone.presentation.far_trees.is_none());
    assert!(zone.simulation.props.is_empty() && zone.presentation.props.is_empty());
    assert!(zone.simulation.anchors.is_empty() && zone.simulation.terrain.is_none());
    assert!(zone.simulation.spawners.iter().any(|spawner| spawner.name.as_str() == "player_start"));
    assert!(
        !zone.simulation.spawners.is_empty() && !zone.presentation.cells.is_empty(),
        "the rest came across"
    );

    // Its digest, of the values the simulation reads and of what it references (each read here as its ID's
    // bytes), as pinned when water came (M6 W2): this holds the upgrade's digest steady from then on, through
    // every later version's upgrade. That water moved no zone without it is `shipped_digests.rs`'s to show,
    // whose lines were pinned before water existed.
    let ids: Vec<AssetId> = zone.references();
    let stand_ins: Vec<[u8; 16]> = ids.iter().map(|id| id.to_bytes()).collect();
    let read = |id: AssetId| ids.iter().position(|&held| held == id).map(|at| &stand_ins[at][..]);
    assert_eq!(zone.simulation_digest(read).expect("digests"), 0x8133_3b7b_214b_4579, "v{version}");
}
