//! Research integration test for the pinned M6 sapphire_zone crate.
//! The fixtures are upstream data extracted at run time by check.py.
//! Also supports standalone pure-logic verification (`--cfg standalone_test`).
#[cfg(not(standalone_test))]
use std::{fs, path::Path};

#[cfg(not(standalone_test))]
use sapphire_reflect::Versioned;
#[cfg(not(standalone_test))]
use sapphire_serialize::{
    AssetId,
    cooked::{AlignedVec, schema_version},
};
#[cfg(not(standalone_test))]
use sapphire_zone::{ArchivedZone, EncounterDocument, Zone, ZoneDocument, ZoneFroxels, ZoneSimulation};

#[cfg(not(standalone_test))]
const GROUND: u64 = 0xa718_8054_21f1_f279;
#[cfg(not(standalone_test))]
const HUB: u64 = 0xf86c_fde0_88b0_ae1b;

/// Validate finite `sun_share` in `[0.0, 1.0]` for both v31 and v32 zones (P0 B-01).
fn validate_sun_share(sun_share: Option<f32>) -> Result<(), &'static str> {
    if let Some(s) = sun_share {
        if !s.is_finite() || !(0.0..=1.0).contains(&s) {
            return Err("invalid froxels.sun_share: must be finite and in [0.0, 1.0]");
        }
    }
    Ok(())
}

/// Single-pass `Zone::upgrade_and_validate()` wrapper (fixes P0 B-01 at L59-64):
/// Even when `Zone::upgrade()` returns `Ok(None)` for current-version blobs, unconditionally
/// execute full `Zone::read()` rkyv bytecheck and finite `froxels.sun_share` validation so
/// truncated 16-byte payloads and NaN/Inf/out-of-range fields can NEVER bypass validation.
#[cfg(not(standalone_test))]
#[derive(Debug)]
enum ValidatedZone<'a> {
    Current(&'a ArchivedZone),
    Upgraded(AlignedVec),
}

#[cfg(not(standalone_test))]
impl<'a> ValidatedZone<'a> {
    fn archive(&self) -> &ArchivedZone {
        match self {
            Self::Current(z) => z,
            Self::Upgraded(buf) => Zone::read(buf).expect("upgraded buffer already validated"),
        }
    }

    fn bytes<'b>(&'b self, original: &'b AlignedVec) -> &'b AlignedVec {
        match self {
            Self::Current(_) => original,
            Self::Upgraded(buf) => buf,
        }
    }

    fn was_upgraded(&self) -> bool {
        matches!(self, Self::Upgraded(_))
    }
}

#[cfg(not(standalone_test))]
fn upgrade_and_validate(bytes: &AlignedVec) -> Result<ValidatedZone<'_>, String> {
    match Zone::upgrade(bytes).map_err(|e| e.to_string())? {
        Some(upgraded) => {
            let zone = Zone::read(&upgraded).map_err(|e| e.to_string())?;
            let share = zone.presentation.froxels.as_ref().map(|air| air.to_native().sun_share);
            validate_sun_share(share).map_err(str::to_owned)?;
            Ok(ValidatedZone::Upgraded(upgraded))
        }
        None => {
            // Unconditionally run rkyv bytecheck + invariant check on current-version blobs!
            let zone = Zone::read(bytes).map_err(|e| e.to_string())?;
            let share = zone.presentation.froxels.as_ref().map(|air| air.to_native().sun_share);
            validate_sun_share(share).map_err(str::to_owned)?;
            Ok(ValidatedZone::Current(zone))
        }
    }
}

#[cfg(not(standalone_test))]
fn baked(path: &Path) -> AlignedVec {
    let mut bytes = AlignedVec::new();
    bytes.extend_from_slice(&fs::read(path).unwrap());
    bytes
}

// Use the dependency bytes a BakedZone loads, including the encounter cooked from
// the matching document. The separate upstream shipped_digests test uses ID bytes.
#[cfg(not(standalone_test))]
fn digest(zone: &ArchivedZone, dir: &Path, stem: &str) -> u64 {
    let colliders = baked(&dir.join(format!("{stem}.scol")));
    let nav = baked(&dir.join(format!("{stem}.snav")));
    let cart = AssetId::from_text("5d3a9e21-7c44-4b0e-9f16-0a8ce3b7d214");
    let meta = fs::read_to_string(dir.join("cart_yard.encounter.ron.meta")).unwrap();
    assert!(meta.contains(&format!("id: \"{cart}\"")));
    let ron = fs::read_to_string(dir.join("cart_yard.encounter.ron")).unwrap();
    let encounter = EncounterDocument::from_ron(&ron).unwrap().cook().unwrap().to_cooked().unwrap();
    let sim = &zone.simulation;
    assert_eq!(sim.encounters.len(), usize::from(stem == "proving_ground"));
    let collision = *sim.colliders.as_ref().unwrap();
    let navigation = *sim.navigation.as_ref().unwrap();
    zone.simulation_digest(|id| {
        if id == collision {
            Some(&colliders)
        } else if id == navigation {
            Some(&nav)
        } else if id == cart {
            Some(&encounter)
        } else {
            None
        }
    })
    .unwrap()
}

#[cfg(not(standalone_test))]
fn refusals(bytes: &AlignedVec, version: u32) {
    for cut in 0..bytes.len() {
        let mut trunc = AlignedVec::<16>::new();
        trunc.extend_from_slice(&bytes[..cut]);
        assert!(upgrade_and_validate(&trunc).is_err(), "v{version} accepted {cut} bytes");
    }
    // P0 B-01 FIX: A self-consistent 48 B envelope containing only 16 archive bytes MUST be
    // rejected in 1 pass by `upgrade_and_validate()` for EVERY version, including current!
    let mut short = AlignedVec::<16>::new();
    short.extend_from_slice(&bytes[..48]);
    short[24..32].copy_from_slice(&16u64.to_le_bytes());
    assert_eq!(schema_version::<Zone>(&short).unwrap(), version);
    assert!(
        upgrade_and_validate(&short).is_err(),
        "v{version} upgrade_and_validate silently accepted truncated 16 B current-version payload"
    );
}

#[cfg(not(standalone_test))]
#[test]
fn retained_zone_cooks() {
    assert_eq!((Zone::VERSION, ZoneSimulation::VERSION), (31, 5));
    let cases = Path::new("../../cases");
    for (stem, golden) in [("proving_ground", GROUND), ("proving_hub", HUB)] {
        let file = format!("{stem}.szone");
        let expected = baked(&cases.join("31").join(&file));
        for version in 29..=31 {
            let dir = cases.join(version.to_string());
            let bytes = baked(&dir.join(&file));
            assert_eq!(schema_version::<Zone>(&bytes).unwrap(), version);
            refusals(&bytes, version);
            let validated = upgrade_and_validate(&bytes).unwrap();
            assert_eq!(validated.was_upgraded(), version < 31);
            assert_eq!(Zone::read(&bytes).is_err(), version < 31);
            let current = validated.bytes(&bytes);
            let zone = validated.archive();
            assert!(zone.presentation.floaters.is_empty());
            assert!(zone.presentation.froxels.is_none());
            let actual = digest(zone, &dir, stem);
            assert_eq!(actual, golden);
            assert!(current[..] == expected[..], "v{version} {stem} differs from v31");
            println!("v{version} {stem} {} B digest={actual:016x} identical=true", bytes.len());
        }
    }
}

#[cfg(not(standalone_test))]
#[test]
fn v31_froxel_share() {
    let stem = "proving_ground";
    let dir = Path::new("../../cases/31");
    let bytes = baked(&dir.join("proving_ground.szone"));
    let mut zone: Zone = rkyv::deserialize::<_, rkyv::rancor::Error>(Zone::read(&bytes).unwrap()).unwrap();
    let source = fs::read_to_string("../../content/zones/proving_ground/proving_ground.zone.ron").unwrap();
    let doc =
        |field: &str| ZoneDocument::from_ron(&source.replacen("data: (", &format!("data: ({field}"), 1));
    for (field, expected) in [
        ("", None),
        ("froxels: Some(()),", Some(0.0)),
        ("froxels: Some((sun_share: 0.0)),", Some(0.0)),
        ("froxels: Some((sun_share: 0.375)),", Some(0.375)),
        ("froxels: Some((sun_share: 1.0)),", Some(1.0)),
    ] {
        zone.presentation.froxels = doc(field).unwrap().froxels;
        let cooked = zone.to_cooked().unwrap();
        let validated = upgrade_and_validate(&cooked).unwrap();
        assert!(!validated.was_upgraded());
        let read = validated.archive();
        let froxels = read.presentation.froxels.as_ref().map(|air| air.to_native());
        assert_eq!(froxels.map(|air| air.sun_share), expected);
        assert_eq!(digest(read, dir, stem), GROUND);
    }
    for (literal, value) in [
        ("-0.01", -0.01),
        ("1.01", 1.01),
        ("NaN", f32::NAN),
        ("inf", f32::INFINITY),
        ("-inf", f32::NEG_INFINITY),
    ] {
        let field = format!("froxels: Some((sun_share: {literal})),");
        let message = doc(&field).unwrap_err().to_string();
        assert!(message.contains("sun_share"), "{literal} document: {message}");
        zone.presentation.froxels = Some(ZoneFroxels { sun_share: value });
        let cooked = zone.to_cooked().unwrap();
        // P0 B-01 FIX: 1-pass upgrade_and_validate rejects non-finite/OOB sun_share immediately!
        let message = upgrade_and_validate(&cooked).unwrap_err();
        assert!(message.contains("sun_share"), "{literal} upgrade_and_validate: {message}");
    }
}

#[cfg(all(test, standalone_test))]
mod standalone_tests {
    use super::*;

    // Pure-logic mirror of the 1-pass upgrade_and_validate state machine.
    fn one_pass_check(
        header_version: u32,
        current_version: u32,
        payload_len: usize,
        min_archive_len: usize,
        sun_share: Option<f32>,
    ) -> Result<bool, &'static str> {
        let upgraded = if header_version < current_version {
            true
        } else if header_version == current_version {
            false
        } else {
            return Err("unsupported future zone schema");
        };
        if payload_len < min_archive_len {
            return Err("truncated rkyv archive payload");
        }
        validate_sun_share(sun_share)?;
        Ok(upgraded)
    }

    #[test]
    fn one_pass_upgrade_and_validate_rejects_short_and_nan() {
        assert_eq!(one_pass_check(31, 31, 6652, 64, Some(0.375)), Ok(false));
        assert_eq!(one_pass_check(29, 31, 6652, 64, None), Ok(true));
        // Previously bypassed on current version (v31/v32): 16 B truncated archive MUST fail!
        assert!(one_pass_check(31, 31, 16, 64, Some(0.0)).is_err());
        assert!(one_pass_check(32, 32, 16, 64, Some(0.0)).is_err());
        for bad in [-0.01, 1.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(one_pass_check(31, 31, 6652, 64, Some(bad)).is_err());
            assert!(one_pass_check(32, 32, 6652, 64, Some(bad)).is_err());
        }
    }
}
