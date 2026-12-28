//! Compiled separately with M6's v32 and v33 crates. The two programs exchange
//! cooked archives only. No test-only writer from a newer revision is used.
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{AlignedVec, schema_version};
use sapphire_zone::{Bounds, Zone, ZoneDocument, ZoneError, ZoneGeometry, ZoneSimulation};
use std::{fs, path::Path};

pub const ZONES: [&str; 2] = ["proving_ground", "proving_hub"];

pub fn load(path: impl AsRef<Path>) -> AlignedVec {
    let mut bytes = AlignedVec::new();
    bytes.extend_from_slice(&fs::read(path).unwrap());
    bytes
}

/// A current header skips the rewrite. It never skips the archive and field checks.
pub fn checked(bytes: &[u8]) -> Result<Option<AlignedVec>, ZoneError> {
    let upgrade = Zone::upgrade(bytes)?;
    Zone::read(upgrade.as_deref().unwrap_or(bytes))?;
    Ok(upgrade)
}

pub fn migrate(bytes: AlignedVec, version: u32) -> AlignedVec {
    assert_eq!(schema_version::<Zone>(&bytes).unwrap(), version);
    assert_eq!(ZoneSimulation::VERSION, 5);
    let upgrade = checked(&bytes).unwrap();
    assert_eq!(upgrade.is_some(), version < Zone::VERSION);
    assert_eq!(Zone::read(&bytes).is_err(), version < Zone::VERSION);
    let selected = upgrade.unwrap_or(bytes);
    assert!(checked(&selected).unwrap().is_none());
    selected
}

/// Deliberately interleave a cell with backdrop entries. Far indices address
/// the cooked order (backdrop first), not the authored order.
const SOURCE: &str = r#"(
    type: "sapphire::zone::ZoneDocument",
    version: 2,
    data: (
        grid: (cell_size: 16.0),
        froxels: Some((sun_share: 0.375)),
        instances: [
            (id: "buoy", mesh: "792fe183-602f-4d4c-88aa-83b91d58321f",
                at: (8.0, 0.0, 8.0), floats: Some((size: 0.8, tether: 2.5))),
            (id: "west", mesh: "6921cc2c-8755-445f-b7be-a7686b2e9920",
                at: (-80.0, 0.0, 0.0), backdrop: true, far: true),
            (id: "arch", mesh: "b8e2c204-bf92-488e-89ea-2e2d0bbbb7a5",
                at: (40.0, 0.0, 0.0), backdrop: true),
            (id: "east", mesh: "6921cc2c-8755-445f-b7be-a7686b2e9920",
                at: (80.0, 0.0, 0.0), backdrop: true, far: true),
        ],
    ),
)"#;

pub fn document() -> (ZoneDocument, ZoneGeometry) {
    let doc = ZoneDocument::from_ron(SOURCE).unwrap();
    let instances = doc
        .instances
        .iter()
        .map(|item| Bounds {
            min: item.at.map(|x| x - 0.5),
            max: item.at.map(|x| x + 0.5),
        })
        .collect();
    (
        doc,
        ZoneGeometry {
            instances,
            ..Default::default()
        },
    )
}

/// Each native writer produces one valid archive and malformed variants that
/// still pass bytecheck. Match the field, so an unrelated failure can't pass.
pub fn controls(mut check: impl FnMut(&str, AlignedVec, &str)) {
    let (doc, geometry) = document();
    let zone = doc.cook(geometry).unwrap();
    assert_eq!(zone.presentation.far, [0, 2]);
    assert_eq!(zone.presentation.floaters[0].instance, 3);
    assert_eq!(zone.presentation.froxels.unwrap().sun_share, 0.375);
    check("populated", zone.to_cooked().unwrap(), "");
    for (name, indices) in [
        ("duplicate", vec![0, 0]),
        ("descending", vec![2, 0]),
        ("cell", vec![3]),
        ("past_end", vec![u32::MAX]),
    ] {
        let mut altered = zone.clone();
        altered.presentation.far = indices;
        check(name, altered.to_cooked().unwrap(), "far instance");
    }
    for (name, share) in [
        ("negative", -0.01),
        ("above", 1.01),
        ("nan", f32::NAN),
        ("positive_inf", f32::INFINITY),
        ("negative_inf", f32::NEG_INFINITY),
    ] {
        let mut altered = zone.clone();
        altered.presentation.froxels.as_mut().unwrap().sun_share = share;
        check(name, altered.to_cooked().unwrap(), "sun_share");
    }
}
