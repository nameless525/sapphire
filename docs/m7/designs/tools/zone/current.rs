//! Native line-78 consumer. The staged bytes came from a separate v32 build.
mod shared;
use sapphire_reflect::Versioned;
use sapphire_serialize::{
    AssetId,
    cooked::{AlignedVec, schema_version},
};
use sapphire_zone::{
    ArchivedZone, CookedScatterCell, CookedZoneFoliage, EncounterDocument, ScatterInstance, ScatterSet,
    Zone,
    foliage::{FAR_TREES_PART, Placed},
};
use shared::{ZONES, checked, controls, document, load, migrate};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn native(bytes: &[u8]) -> Zone {
    rkyv::deserialize::<_, rkyv::rancor::Error>(Zone::read(bytes).unwrap()).unwrap()
}

fn digest(zone: &ArchivedZone, dir: &Path, stem: &str) -> u64 {
    let colliders = load(dir.join(format!("{stem}.scol")));
    let nav = load(dir.join(format!("{stem}.snav")));
    let cart = AssetId::from_text("5d3a9e21-7c44-4b0e-9f16-0a8ce3b7d214");
    let meta = fs::read_to_string(dir.join("cart_yard.encounter.ron.meta")).unwrap();
    assert!(meta.contains(&format!("id: \"{cart}\"")));
    let source = fs::read_to_string(dir.join("cart_yard.encounter.ron")).unwrap();
    let encounter = EncounterDocument::from_ron(&source)
        .unwrap()
        .cook()
        .unwrap()
        .to_cooked()
        .unwrap();
    let sim = &zone.simulation;
    let mut assets = vec![
        (*sim.colliders.as_ref().unwrap(), colliders),
        (*sim.navigation.as_ref().unwrap(), nav),
    ];
    if stem == "proving_ground" {
        assets.push((cart, encounter));
    }
    assets.sort_by_key(|&(id, _)| id);
    assert_eq!(
        zone.references(),
        assets.iter().map(|&(id, _)| id).collect::<Vec<_>>()
    );
    let lookup = |id| {
        assets
            .iter()
            .find(|(key, _)| *key == id)
            .map(|(_, data)| data.as_slice())
    };
    for &(missing, _) in &assets {
        assert!(
            zone.simulation_digest(|id| if id == missing { None } else { lookup(id) })
                .is_err()
        );
    }
    zone.simulation_digest(lookup).unwrap()
}

fn refusals(bytes: &AlignedVec, version: u32) {
    for cut in 0..bytes.len() {
        assert!(
            checked(&bytes[..cut]).is_err(),
            "v{version} accepted prefix {cut}"
        );
    }
    let mut extra = bytes.clone();
    extra.extend_from_slice(&[0]);
    assert!(checked(&extra).is_err());
    for offset in [0, 4, 8, 24] {
        let mut wrong = bytes.clone();
        wrong[offset] ^= 1;
        assert!(checked(&wrong).is_err());
    }
    for unsupported in [7u32, 34] {
        let mut wrong = bytes.clone();
        wrong[16..20].copy_from_slice(&unsupported.to_le_bytes());
        assert_eq!(schema_version::<Zone>(&wrong).unwrap(), unsupported);
        assert!(checked(&wrong).is_err());
    }
    let mut short = AlignedVec::<16>::new();
    short.extend_from_slice(&bytes[..48]);
    short[24..32].copy_from_slice(&16u64.to_le_bytes());
    assert_eq!(schema_version::<Zone>(&short).unwrap(), version);
    if version == 33 {
        assert!(Zone::upgrade(&short).unwrap().is_none());
    }
    assert!(checked(&short).is_err());
}

fn historical(root: &Path) {
    let now = root.join("33");
    let day = |version| fs::read_to_string(root.join(format!("{version}/proving_hub_day.ron"))).unwrap();
    let old_day = day(31);
    let new_day = day(33);
    assert_ne!(old_day, new_day);
    assert_eq!(old_day.replacen("scatter: 0.78", "scatter: 0.5", 1), new_day);
    for stem in ZONES {
        let file = format!("{stem}.szone");
        let golden = load(now.join(&file));
        let expected = native(&golden);
        for version in 8..=33 {
            let dir = root.join(version.to_string());
            let raw = load(dir.join(&file));
            let size = raw.len();
            refusals(&raw, version);
            let direct = migrate(raw, version);
            if version <= 32 {
                let staged = migrate(load(dir.join(format!("{stem}.via32"))), 32);
                assert!(direct[..] == staged[..], "v{version} {stem} differs via v32");
            }
            let zone = Zone::read(&direct).unwrap();
            let pres = &zone.presentation;
            assert!(pres.floaters.is_empty() && pres.froxels.is_none());
            assert!(pres.far.is_empty() && pres.far_trees.is_none());
            let decoded = native(&direct);
            assert_eq!(decoded.simulation, expected.simulation);
            assert!(decoded.to_cooked().unwrap()[..] == direct[..]);
            let mut model = expected.clone();
            let presentation = &mut model.presentation;
            if stem == "proving_hub" {
                // v32 already had the new source, but its retained .szone still
                // embeds the old day. Only the v33 bake picks up the new text.
                assert_eq!(&day(version), if version < 32 { &old_day } else { &new_day });
                if version < 33 {
                    presentation.day = Some(old_day.clone());
                }
            } else {
                // First appearance in these retained grounds, not necessarily
                // the first schema capable of expressing each field.
                if version < 10 {
                    presentation.rooms.clear();
                }
                if version < 21 {
                    presentation.sounds = Default::default();
                    presentation.effects.clear();
                }
                if version < 23 {
                    presentation.shelter = None;
                }
                if version < 28 {
                    presentation.ambience = Default::default();
                }
            }
            assert!(
                model.to_cooked().unwrap()[..] == direct[..],
                "unexplained v{version} {stem} bytes"
            );
            let original = digest(zone, &dir, stem);
            let fixed = digest(zone, &now, stem);
            let same = direct[..] == golden[..];
            println!(
                "v{version} {stem} bytes={size} digest={original:016x} fixed={fixed:016x} exact={same}"
            );
        }
    }
}

fn populated(root: &Path) {
    let mut invalid = 0;
    controls(|name, current, error| {
        let old = load(root.join(format!("{name}.v32")));
        assert_eq!(schema_version::<Zone>(&old).unwrap(), 32);
        sapphire_serialize::access::<Zone>(&current).unwrap();
        assert!(Zone::upgrade(&current).unwrap().is_none());
        if error.is_empty() {
            let migrated = migrate(old, 32);
            assert!(migrated[..] == current[..]);
            let p = &Zone::read(&migrated).unwrap().presentation;
            assert!(p.far_trees.is_none());
            assert_eq!(
                (0..4).map(|i| p.is_far(i)).collect::<Vec<_>>(),
                [true, false, true, false]
            );
            assert_eq!(p.floats(3).unwrap().tether, 2.5);
        } else {
            for bytes in [old, current] {
                let failure = checked(&bytes).unwrap_err().to_string();
                assert!(failure.contains(error), "{name} yielded {failure}");
                invalid += 1;
            }
        }
    });
    let (mut doc, _) = document();
    doc.instances[1].backdrop = false;
    assert!(doc.check().unwrap_err().to_string().contains("instances[1].far"));
    doc.instances[1].backdrop = true;
    doc.colliders = Some(doc.instances[1].mesh);
    doc.instances[1].colliders.push("rock".into());
    assert!(
        doc.check()
            .unwrap_err()
            .to_string()
            .contains("far dressing names no collider")
    );
    println!("v33 populated=1 invalid={invalid} invalid_documents=2");
}

fn trees(root: &Path) {
    let base = AssetId::from_text("83d737a4-ce7c-4645-ada1-2542a72cc552");
    let tree_id = base.sub_asset(FAR_TREES_PART);
    let (mut doc, mut geometry) = document();
    let mut orphan = doc.cook(geometry.clone()).unwrap();
    orphan.presentation.far_trees = Some(tree_id);
    let bad = orphan.to_cooked().unwrap();
    assert!(Zone::upgrade(&bad).unwrap().is_none());
    assert!(checked(&bad).unwrap_err().to_string().contains("without foliage"));

    let foliage = base.sub_asset("grove");
    let mut cells = Vec::new();
    let mut sets = Vec::new();
    let mut expected = Vec::new();
    for (x, id) in [(-1, 10), (0, 20)] {
        let coord = [x, 0];
        cells.push(CookedScatterCell {
            coord,
            scatter: base.sub_asset(&format!("scatter.{x}.0")),
        });
        let plant = |kind, n: u64| Placed {
            kind,
            id: id + n,
            instance: ScatterInstance::new(
                [16.0 * x as f32 + n as f32, 0.0, 3.0],
                n as u8,
                120,
                45,
                if kind == 0 { 9 } else { 0 },
            ),
        };
        let plants = vec![plant(0, 3), plant(1, 2), plant(0, 1)];
        expected.extend([plants[2], plants[0]]);
        sets.push(ScatterSet::from_placed(coord, plants).to_cooked().unwrap());
    }
    let read = sets
        .iter()
        .map(|s| ScatterSet::read(s).unwrap())
        .collect::<Vec<_>>();
    let far = ScatterSet::far_trees(read.iter().copied(), |kind| kind == 0).unwrap();
    let packed = far.to_cooked().unwrap();
    assert_eq!(
        ScatterSet::read(&packed).unwrap().plants().collect::<Vec<_>>(),
        expected
    );
    assert!(
        ScatterSet::far_trees(read, |_| false)
            .unwrap()
            .instances
            .is_empty()
    );
    let mut missing = far;
    missing.ids.pop();
    assert!(ScatterSet::read(&missing.to_cooked().unwrap()).is_err());

    let collider_id = AssetId::from_text("af99346e-5f08-439e-9d9b-70fa76fa0935");
    let colliders = load(root.join("33/proving_ground.scol"));
    doc.colliders = Some(collider_id);
    doc.foliage = Some(foliage);
    geometry.foliage = Some(CookedZoneFoliage { foliage, cells });
    let plain = doc.cook(geometry.clone()).unwrap().to_cooked().unwrap();
    geometry.far_trees = Some(tree_id);
    let named = doc.cook(geometry).unwrap().to_cooked().unwrap();
    let (before, after) = (Zone::read(&plain).unwrap(), Zone::read(&named).unwrap());
    assert!(before.presentation.far_trees.is_none());
    assert_eq!(after.presentation.far_trees.as_ref(), Some(&tree_id));
    assert_eq!(before.references(), [collider_id]);
    assert_eq!(after.references(), [collider_id]);
    let mut refs = before.presentation_references();
    assert!(!refs.contains(&tree_id));
    refs.push(tree_id);
    refs.sort_unstable();
    assert_eq!(after.presentation_references(), refs);
    let read = |id| (id == collider_id).then_some(colliders.as_slice());
    assert_eq!(
        before.simulation_digest(read).unwrap(),
        after.simulation_digest(read).unwrap()
    );
    println!(
        "v33 cells={} trees={} orphan_rejected=true missing_id_rejected=true",
        sets.len(),
        expected.len()
    );
}

fn main() {
    assert_eq!(Zone::VERSION, 33);
    let root = PathBuf::from(std::env::args_os().nth(1).unwrap());
    historical(&root);
    populated(&root);
    trees(&root);
}
