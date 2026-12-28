//! A valid ZoneSimulation digest can include navmesh bytes a game refuses.
//! Pass the actual historical bytes through line 78's gameplay loader.
use sapphire_gameplay::{ZoneGround, ZoneLoadError, replay::baked_zone};
use sapphire_navmesh::NavMeshError;
use sapphire_serialize::{AssetId, CookedError, cooked::AlignedVec};
use sapphire_zone::{EncounterDocument, Zone, pack_name};
use std::{fs, path::PathBuf};

fn aligned(bytes: &[u8]) -> AlignedVec {
    let mut data = AlignedVec::new();
    data.extend_from_slice(bytes);
    data
}

fn main() {
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let cart = AssetId::from_text("5d3a9e21-7c44-4b0e-9f16-0a8ce3b7d214");
    let source = fs::read_to_string(root.join("33/cart_yard.encounter.ron")).unwrap();
    let encounter = EncounterDocument::from_ron(&source)
        .unwrap()
        .cook()
        .unwrap()
        .to_cooked()
        .unwrap();
    for stem in ["proving_ground", "proving_hub"] {
        let embedded = baked_zone(stem).unwrap();
        let golden = embedded.load().unwrap().digest();
        let current = aligned(embedded.navmesh);
        let mut refused = 0;
        let mut accepted = 0;
        for version in 8..=33 {
            let dir = root.join(version.to_string());
            let file = |ext| aligned(&fs::read(dir.join(format!("{stem}.{ext}"))).unwrap());
            let original = file("szone");
            let selected = Zone::upgrade(&original).unwrap().unwrap_or(original);
            let zone = Zone::read(&selected).unwrap();
            let collision = *zone.simulation.colliders.as_ref().unwrap();
            let navigation = *zone.simulation.navigation.as_ref().unwrap();
            let colliders = file("scol");
            let load = |nav: &[u8]| {
                ZoneGround::from_cooked(embedded.asset, &pack_name(stem), &selected, |id| {
                    if id == collision {
                        Some(colliders.as_slice())
                    } else if id == navigation {
                        Some(nav)
                    } else if id == cart {
                        Some(encounter.as_slice())
                    } else {
                        None
                    }
                })
            };
            let own = load(&file("snav"));
            if version < 18 {
                assert!(matches!(
                    own,
                    Err(ZoneLoadError::NavMesh(NavMeshError::Cooked(CookedError::Stale {
                        found: 1,
                        current: 2
                    })))
                ));
                refused += 1;
            } else {
                assert_eq!(own.unwrap().digest(), golden);
                accepted += 1;
            }
            assert_eq!(load(&current).unwrap().digest(), golden);
        }
        println!("{stem} stale_nav={refused} own_nav={accepted} fixed={golden:016x}");
    }
}
