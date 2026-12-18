use ed25519_dalek::{Signer, SigningKey};

use super::*;
use crate::pack::{Codec, PackAsset, PackHeader, write_pack};
use crate::{AssetId, AssetKind};

/// A key from a fixed seed: no key is ever made from entropy or kept in a file.
fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn public(seed: u8) -> PublicKey {
    key(seed).verifying_key().to_bytes()
}

/// A small real pack, its bytes depending on `seed`.
fn pack_bytes(seed: u8) -> Vec<u8> {
    let bytes: Vec<u8> = (0..3000u32).map(|index| (index / 5) as u8 ^ seed).collect();
    let asset =
        PackAsset::encode(AssetId::from_bytes([seed; 16]), AssetKind::Mesh, Codec::Zstd, &bytes, vec![], 3)
            .expect("encodes");
    write_pack(vec![asset]).expect("writes")
}

fn released(name: &str, bytes: &[u8]) -> ReleasedPack {
    let header = PackHeader::read(bytes).expect("a pack");
    ReleasedPack { name: name.to_owned(), size: bytes.len() as u64, header_hash: header.hash(), group: None }
}

fn file(path: &str, text: &str, patchable: bool) -> ReleasedFile {
    ReleasedFile {
        path: path.to_owned(),
        size: text.len() as u64,
        hash: *blake3::hash(text.as_bytes()).as_bytes(),
        patchable,
    }
}

/// A release shaped like the game's: its packs' names, real pack headers, and the documents beside them, its
/// Japanese voice an optional group (M6 U13b).
fn release(version: u64) -> Manifest {
    let mut release = required(version);
    release.packs.iter_mut().find(|pack| pack.name == "vo_ja").expect("a voice pack").group =
        Some("vo_ja".to_owned());
    release
}

/// [`release`] with every pack required, as a format 1 manifest has them.
fn required(version: u64) -> Manifest {
    let names = ["audio", "fonts", "loc", "shared", "ui", "vo_en", "vo_ja", "zone_lantern_ward", "zone_town"];
    Manifest {
        version,
        expires: 2_000_000_000,
        min_app_build: 1200,
        cook: "desktop".to_owned(),
        successor_keys: vec![public(1)],
        packs: names
            .iter()
            .enumerate()
            .map(|(index, name)| released(name, &pack_bytes(index as u8 + 1)))
            .collect(),
        files: vec![
            file("NOTICES.txt", "the fonts' licenses", true),
            file("documents/flags.ron", "flags", false),
            file("documents/game.documents.ron", "the list", false),
            file("documents/game.flow.ron", "the flow", false),
            file("documents/ui/menus.ron", "menus", true),
        ],
    }
}

fn signed(manifest: &Manifest, keys: &[&SigningKey]) -> Vec<u8> {
    let body = manifest.body().expect("a valid manifest");
    let signatures: Vec<ManifestSignature> = keys
        .iter()
        .map(|key| ManifestSignature {
            key: key.verifying_key().to_bytes(),
            signature: key.sign(&body).to_bytes(),
        })
        .collect();
    manifest.encode(&signatures).expect("encodes")
}

#[test]
fn manifests_round_trip_and_encode_one_way() {
    let manifest = release(7);
    let unsigned = manifest.encode(&[]).unwrap();
    assert_eq!(Manifest::read(&unsigned).unwrap(), manifest);
    assert_eq!(unsigned, [manifest.body().unwrap(), vec![0]].concat(), "unsigned: the body and a zero");
    let bytes = signed(&manifest, &[&key(1)]);
    assert_eq!(Manifest::read(&bytes).unwrap(), manifest);
    assert_eq!(Manifest::verify(&bytes, &[public(1)]).unwrap(), manifest);
    assert_eq!(bytes[..unsigned.len() - 1], unsigned[..unsigned.len() - 1], "one body, signed or not");
    assert_eq!(manifest.pack("shared").map(|pack| pack.name.as_str()), Some("shared"));
    assert!(manifest.pack("zone_forest").is_none());
    assert!(!manifest.file("documents/game.flow.ron").unwrap().patchable);
    assert!(manifest.file("documents/ui/menus.ron").unwrap().patchable);
}

/// What P0 estimated (about 128 bytes and 72 a pack) against what the layout costs, held so a change to it is
/// a change someone meant.
#[test]
fn a_manifest_costs_what_its_docs_say() {
    let manifest = release(1);
    let bytes = signed(&manifest, &[&key(1)]);
    let names: usize = manifest.packs.iter().map(|pack| 42 + pack.name.len() + group_len(pack)).sum();
    let paths: usize = manifest.files.iter().map(|file| 42 + file.path.len()).sum();
    assert_eq!(bytes.len(), 165 + manifest.cook.len() + names + paths);
}

/// `manifest`'s body as format 1 wrote it (M4 P1): no group on a pack's entry.
fn format_1_body(manifest: &Manifest) -> Vec<u8> {
    assert!(manifest.packs.iter().all(|pack| pack.group.is_none()), "format 1 has no groups");
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&FIRST_FORMAT.to_le_bytes());
    out.extend_from_slice(&manifest.version.to_le_bytes());
    out.extend_from_slice(&manifest.expires.to_le_bytes());
    out.extend_from_slice(&manifest.min_app_build.to_le_bytes());
    out.extend([manifest.successor_keys.len() as u8, manifest.cook.len() as u8]);
    out.extend_from_slice(&(manifest.packs.len() as u16).to_le_bytes());
    out.extend_from_slice(&(manifest.files.len() as u16).to_le_bytes());
    out.extend_from_slice(&[0; 2]);
    manifest.successor_keys.iter().for_each(|key| out.extend_from_slice(key));
    out.extend_from_slice(manifest.cook.as_bytes());
    for pack in &manifest.packs {
        out.push(pack.name.len() as u8);
        out.extend_from_slice(pack.name.as_bytes());
        out.extend_from_slice(&pack.size.to_le_bytes());
        out.extend_from_slice(&pack.header_hash);
    }
    for file in &manifest.files {
        out.extend([u8::from(file.patchable), file.path.len() as u8]);
        out.extend_from_slice(file.path.as_bytes());
        out.extend_from_slice(&file.size.to_le_bytes());
        out.extend_from_slice(&file.hash);
    }
    out
}

/// M6 U13b's migration: a format 1 manifest, as every install before it holds and every release before it was
/// signed, reads as a release whose packs are all required, and its signature still verifies over its own bytes.
#[test]
fn a_format_1_manifest_reads_as_every_pack_required() {
    let manifest = required(4);
    let body = format_1_body(&manifest);
    let signature = key(1).sign(&body).to_bytes();
    let bytes = [body.clone(), vec![1], public(1).to_vec(), signature.to_vec()].concat();
    let read = Manifest::verify(&bytes, &[public(1)]).expect("a signed format 1 manifest verifies");
    assert_eq!(read, manifest);
    assert!(read.groups().is_empty() && read.packs.iter().all(|pack| !pack.is_optional()));
    assert_eq!(Manifest::read(&[body, vec![0]].concat()).expect("reads unsigned"), manifest);
    // What this build writes is format 2, and the same release with a group reads back with it.
    let written = release(4).encode(&[]).unwrap();
    assert_eq!(written[4..8], FORMAT_VERSION.to_le_bytes());
    assert_eq!(Manifest::read(&written).unwrap(), release(4));
    let mut future = written;
    future[4..8].copy_from_slice(&(FORMAT_VERSION + 1).to_le_bytes());
    assert_eq!(Manifest::read(&future), Err(ManifestError::UnsupportedFormat(FORMAT_VERSION + 1)));
}

/// A group is listed with its packs' bytes, and its name and its parts are held to their rules.
#[test]
fn an_optional_group_names_its_packs_and_its_size() {
    let mut manifest = release(1);
    for part in ["vo_de", "vo_de.1"] {
        let mut pack = released(part, &pack_bytes(5));
        pack.group = Some("vo_de".to_owned());
        manifest.packs.push(pack);
    }
    for part in ["vo_ja.1", "vo_ja.2"] {
        let mut pack = released(part, &pack_bytes(11));
        pack.group = Some("vo_ja".to_owned());
        manifest.packs.push(pack);
    }
    manifest.packs.sort_by(|a, b| a.name.cmp(&b.name));
    let read = Manifest::read(&manifest.encode(&[]).unwrap()).unwrap();
    let size: u64 =
        read.packs.iter().filter(|pack| pack.name.starts_with("vo_ja")).map(|pack| pack.size).sum();
    let groups = read.groups();
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[1], ReleasedGroup { name: "vo_ja".to_owned(), size, packs: 3 });
    for group in groups {
        assert_eq!(read.group(&group.name), Some(group));
    }
    assert_eq!(read.group("vo_ja").map(|group| group.size), Some(size));
    assert!(read.group("vo_en").is_none(), "the base language is required");
    assert_eq!(
        read.group_packs("vo_ja").map(|pack| pack.name.as_str()).collect::<Vec<_>>(),
        ["vo_ja", "vo_ja.1", "vo_ja.2"]
    );

    let invalid = |change: &dyn Fn(&mut Manifest)| {
        let mut changed = manifest.clone();
        change(&mut changed);
        assert!(matches!(changed.body(), Err(ManifestError::Invalid { part: "pack", .. })), "{changed:?}");
    };
    for name in ["", "vo_ja.1", "Vo_ja", "vo ja", &"x".repeat(MAX_NAME_LEN + 1)] {
        invalid(&|manifest| manifest.packs[0].group = Some(name.to_owned()));
    }
    invalid(&|manifest| {
        manifest.packs.iter_mut().find(|pack| pack.name == "vo_ja.2").unwrap().group = None;
    });
    invalid(&|manifest| {
        manifest.packs.iter_mut().find(|pack| pack.name == "vo_ja.1").unwrap().group = Some("vo".to_owned());
    });
}

#[test]
fn only_a_trusted_key_makes_a_manifest_verify() {
    let manifest = release(3);
    let unsigned = manifest.encode(&[]).unwrap();
    assert_eq!(Manifest::verify(&unsigned, &[public(1)]), Err(ManifestError::Untrusted));
    let bytes = signed(&manifest, &[&key(2)]);
    assert_eq!(Manifest::verify(&bytes, &[public(1)]), Err(ManifestError::Untrusted));
    assert_eq!(Manifest::verify(&bytes, &[]), Err(ManifestError::Untrusted));
    assert!(Manifest::verify(&bytes, &[public(1), public(2)]).is_ok());

    // A signature by a trusted key over another body is refused, whoever else signed.
    let other = signed(&release(4), &[&key(2)]);
    let forged =
        [manifest.body().unwrap(), vec![1], public(2).to_vec(), other[other.len() - 64..].to_vec()].concat();
    assert_eq!(
        Manifest::verify(&forged, &[public(2)]),
        Err(ManifestError::BadSignature { key: KeyId::of(&public(2)) })
    );
}

#[test]
fn a_malleable_signature_is_refused() {
    let manifest = release(3);
    let mut bytes = signed(&manifest, &[&key(1)]);
    // s + ℓ, where ℓ is the group's order: the same signature to a lax verifier.
    const L: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14, 0, 0,
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];
    let s = bytes.len() - 32;
    let mut carry = 0u16;
    for (byte, add) in bytes[s..].iter_mut().zip(L) {
        let sum = u16::from(*byte) + u16::from(add) + carry;
        *byte = sum as u8;
        carry = sum >> 8;
    }
    assert!(Manifest::verify(&bytes, &[public(1)]).is_err());
}

/// The exit test's hostile manifest: every byte of a signed release flipped, three ways, and the file cut at
/// every length. Each is refused cleanly, by the signature if not before it, and an unchecked read never
/// panics either.
#[test]
fn every_flipped_byte_and_every_truncation_is_refused() {
    let manifest = release(9);
    let bytes = signed(&manifest, &[&key(1)]);
    let trusted = [public(1)];
    for at in 0..bytes.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut hostile = bytes.clone();
            hostile[at] ^= flip;
            assert!(Manifest::verify(&hostile, &trusted).is_err(), "byte {at} ^ {flip:#x} passed");
            let _ = Manifest::read(&hostile);
        }
    }
    for len in 0..bytes.len() {
        assert!(Manifest::verify(&bytes[..len], &trusted).is_err(), "cut at {len} passed");
        assert!(Manifest::read(&bytes[..len]).is_err(), "cut at {len} read");
    }
    let longer = [bytes.clone(), vec![0]].concat();
    assert_eq!(Manifest::read(&longer), Err(ManifestError::TrailingBytes(1)));
    assert_eq!(Manifest::read(&vec![0; MAX_LEN + 1]), Err(ManifestError::TooLong(MAX_LEN + 1)));
}

/// Fields no signature would catch on their own: each one's rule holds on read, and on write.
#[test]
fn what_a_manifest_names_is_held_to_its_rules() {
    let invalid = |change: &dyn Fn(&mut Manifest)| {
        let mut manifest = release(1);
        change(&mut manifest);
        let written = manifest.body();
        assert!(matches!(written, Err(ManifestError::Invalid { .. })), "{manifest:?} wrote: {written:?}");
    };
    for path in [
        "../escape",
        "documents/../../x",
        "/abs",
        "documents//x",
        ".hidden",
        "a\\b",
        "doc s",
        "x.spack",
        FILE_NAME,
    ] {
        invalid(&|manifest| manifest.files[0].path = path.to_owned());
    }
    invalid(&|manifest| manifest.files.push(file("notices.txt", "", true)));
    invalid(&|manifest| manifest.files.swap(1, 2));
    invalid(&|manifest| manifest.files[0].size = MAX_FILE_SIZE + 1);
    // A part's name is its pack's, `.` and its number from 1 (M6 K2).
    for name in [
        "",
        "Shared",
        "zone/town",
        "..",
        "a.b",
        "a.0",
        "a.01",
        "a.",
        ".1",
        "A.1",
        "a.1.2",
        &"x".repeat(MAX_NAME_LEN + 1),
    ] {
        invalid(&|manifest| manifest.packs[0].name = name.to_owned());
    }
    let mut parts = release(1);
    for part in 1..=10 {
        parts.packs.push(released(&crate::pack::part_name("zone_town", part), &pack_bytes(9)));
    }
    parts.packs.sort_by(|a, b| a.name.cmp(&b.name));
    for name in ["zone_town.2", "zone_town.4096"] {
        invalid(&|manifest| manifest.packs.push(released(name, &pack_bytes(9))));
    }
    invalid(&|manifest| manifest.packs.last_mut().unwrap().name = "zone_town.1".into());
    let bytes = parts.encode(&[]).expect("parts' names are a pack's");
    assert_eq!(Manifest::read(&bytes).expect("reads").packs, parts.packs);
    invalid(&|manifest| manifest.packs.swap(0, 1));
    invalid(&|manifest| manifest.packs[1].name = manifest.packs[0].name.clone());
    invalid(&|manifest| manifest.packs[0].size = 255);
    invalid(&|manifest| manifest.packs[0].size = MAX_PACK_SIZE + 1);
    invalid(&|manifest| manifest.cook = "Desktop".to_owned());
    invalid(&|manifest| manifest.cook = String::new());
    invalid(&|manifest| manifest.successor_keys = vec![public(1), public(1)]);
    invalid(&|manifest| manifest.successor_keys = (1..=5).map(public).collect());
    // Not a point on the curve.
    let off_curve =
        (0..=255).map(|byte| [byte; 32]).find(|key| VerifyingKey::from_bytes(key).is_err()).unwrap();
    invalid(&|manifest| manifest.successor_keys = vec![off_curve]);

    // Bytes no field reads: the reserved pair and a file's other flags.
    let bytes = release(1).encode(&[]).unwrap();
    let mut reserved = bytes.clone();
    reserved[34] = 1;
    assert!(matches!(Manifest::read(&reserved), Err(ManifestError::Invalid { part: "header", .. })));
    let notices = bytes.windows(11).position(|window| window == b"NOTICES.txt").unwrap();
    let mut flags = bytes;
    flags[notices - 2] |= 2;
    assert!(matches!(
        Manifest::read(&flags),
        Err(ManifestError::Invalid { part: "file", reason: "unknown flags", .. })
    ));

    let twice = ManifestSignature { key: public(1), signature: [0; 64] };
    assert!(matches!(
        release(1).encode(&[twice, twice]),
        Err(ManifestError::Invalid { part: "signature", .. })
    ));
}

#[test]
fn a_successor_is_newer_current_for_this_app_and_this_cook() {
    let installed = release(10);
    let now = 1_900_000_000;
    let offer = |change: &dyn Fn(&mut Manifest)| {
        let mut next = release(11);
        change(&mut next);
        installed.accept_successor(&signed(&next, &[&key(1)]), now, 1200)
    };
    assert_eq!(offer(&|_| {}), Ok(release(11)));
    assert_eq!(offer(&|next| next.version = 10), Err(ManifestError::NotNewer { installed: 10, offered: 10 }));
    assert_eq!(offer(&|next| next.version = 3), Err(ManifestError::NotNewer { installed: 10, offered: 3 }));
    assert_eq!(
        offer(&|next| next.expires = now),
        Err(ManifestError::Expired { version: 11, expires: now, now })
    );
    assert_eq!(
        offer(&|next| next.min_app_build = 1201),
        Err(ManifestError::AppTooOld { version: 11, needs: 1201, build: 1200 })
    );
    assert!(matches!(offer(&|next| next.cook = "mobile".to_owned()), Err(ManifestError::OtherCook { .. })));
    let by_another = signed(&release(11), &[&key(2)]);
    assert_eq!(installed.accept_successor(&by_another, now, 1200), Err(ManifestError::Untrusted));

    // A cook's own manifest names no keys: nothing succeeds it but an app build.
    let cooked = Manifest { successor_keys: vec![], ..release(0) };
    assert_eq!(
        cooked.accept_successor(&signed(&release(11), &[&key(1)]), now, 1200),
        Err(ManifestError::Untrusted)
    );
}

/// What the simulation reads stays as the app build shipped it: a patch may change what's marked patchable,
/// and nothing else, and the first file it gets wrong is named.
#[test]
fn a_patch_may_not_add_change_drop_or_unmark_what_the_simulation_reads() {
    let base = release(10);
    let patch = |change: &dyn Fn(&mut Vec<ReleasedFile>)| {
        let mut next = release(11);
        change(&mut next.files);
        next
    };
    let changed = |next: &Manifest| base.unpatchable_change(next).map(str::to_owned);
    let replace = |path: &'static str, by: ReleasedFile| {
        move |files: &mut Vec<ReleasedFile>| {
            let at = files.iter().position(|file| file.path == path).expect("in the release");
            files[at] = by.clone();
        }
    };
    assert_eq!(changed(&patch(&|_| {})), None);
    assert_eq!(
        changed(&patch(&replace("documents/ui/menus.ron", file("documents/ui/menus.ron", "new", true)))),
        None
    );
    assert_eq!(
        changed(&patch(&replace(
            "documents/game.flow.ron",
            file("documents/game.flow.ron", "a new flow", false)
        ))),
        Some("documents/game.flow.ron".to_owned())
    );
    assert_eq!(
        changed(&patch(&replace("documents/flags.ron", file("documents/flags.ron", "flags", true)))),
        Some("documents/flags.ron".to_owned()),
        "unmarked"
    );
    assert_eq!(
        changed(&patch(&|files| files.retain(|file| file.path != "documents/game.flow.ron"))),
        Some("documents/game.flow.ron".to_owned()),
        "dropped"
    );
    let added = patch(&|files| files.insert(1, file("documents/combat/tuning.ron", "tuning", false)));
    assert_eq!(changed(&added), Some("documents/combat/tuning.ron".to_owned()), "added");
    assert_eq!(added.unpatchable_change(&base), Some("documents/combat/tuning.ron"), "either way round");
    // A presentation file made the simulation's is a change to what it reads, too.
    let marked = patch(&replace("documents/ui/menus.ron", file("documents/ui/menus.ron", "menus", false)));
    assert_eq!(changed(&marked), Some("documents/ui/menus.ron".to_owned()));
}

/// Keys rotate one hop at a time: a release signed by the old key and the new names the new one, so a client
/// on the old trust takes it, and from then on only what the new key signs.
#[test]
fn a_signed_successor_rotates_the_keys() {
    let now = 1_900_000_000;
    let installed = release(1);
    let bridge = Manifest { successor_keys: vec![public(2)], ..release(2) };
    let bridge =
        installed.accept_successor(&signed(&bridge, &[&key(1), &key(2)]), now, 1200).expect("bridged");
    let after = signed(&release(3), &[&key(2)]);
    assert_eq!(
        installed.accept_successor(&after, now, 1200),
        Err(ManifestError::Untrusted),
        "two hops at once"
    );
    assert!(bridge.accept_successor(&after, now, 1200).is_ok());
    let by_old = signed(&release(3), &[&key(1)]);
    assert_eq!(
        bridge.accept_successor(&by_old, now, 1200),
        Err(ManifestError::Untrusted),
        "the old key is out"
    );
}

#[test]
fn a_manifest_body_leaves_room_for_the_signature_count() {
    let mut manifest = required(1);
    manifest.files.clear();
    let space = MAX_LEN - manifest.body().unwrap().len() - 1;
    manifest.files = (0..MAX_FILES)
        .map(|index| {
            let width = space / MAX_FILES + usize::from(index < space % MAX_FILES) - 42;
            file(&format!("{index:04}{}", "x".repeat(width - 4)), "", true)
        })
        .collect();
    assert_eq!(manifest.encode(&[]).unwrap().len(), MAX_LEN);
    manifest.files.last_mut().unwrap().path.push('x');
    assert_eq!(manifest.body(), Err(ManifestError::TooLong(MAX_LEN + 1)));
}
