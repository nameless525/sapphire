use sapphire_assets::pack::{Codec, PackAsset, write_pack};
use sapphire_assets::{AssetId, AssetKind};

use super::*;
use crate::documents::ship_documents;
use crate::test_util::TempDir;

const TARGETING: &str = include_str!("../../../../crates/sapphire_simulation/default_targeting.ron");
const HUD: &str = include_str!("../../../../crates/sapphire_ui/default_hud.ron");
/// The shipped list of documents, which says which the simulation reads.
const MANIFEST_FILE_PATH: &str = "documents/game.documents.ron";

/// A key from a fixed seed: tests never make one from entropy, and none is kept in a file.
fn key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn public(seed: u8) -> PublicKey {
    key(seed).verifying_key().to_bytes()
}

fn pack(seed: u8) -> Vec<u8> {
    pack_with_id(seed, seed)
}

fn pack_with_id(seed: u8, id: u8) -> Vec<u8> {
    let bytes: Vec<u8> = (0..70_000u32).map(|index| (index / 3) as u8 ^ seed).collect();
    let asset =
        PackAsset::encode(AssetId::from_bytes([id; 16]), AssetKind::Texture, Codec::Zstd, &bytes, vec![], 3)
            .unwrap();
    write_pack(vec![asset]).unwrap()
}

/// A cook's directory as `cook --packs` leaves it: two packs, the notices, and the game's documents, the
/// targeting (the simulation's) and the HUD (presentation).
struct Cooked {
    dir: TempDir,
}

impl Cooked {
    fn new(name: &str) -> Self {
        let cooked = Self { dir: TempDir::new(name) };
        let source = cooked.dir.path().join("content");
        fs::create_dir_all(source.join("tuning")).unwrap();
        fs::write(source.join("tuning/targeting.ron"), TARGETING).unwrap();
        fs::write(source.join("hud.ron"), HUD).unwrap();
        fs::write(
            source.join(MANIFEST_FILE),
            "(type: \"sapphire::assets::GameDocuments\", version: 1, \
             data: (targeting: Some(\"tuning/targeting.ron\"), hud: Some(\"hud.ron\")))",
        )
        .unwrap();
        fs::create_dir_all(cooked.packs()).unwrap();
        fs::write(cooked.packs().join("shared.spack"), pack(1)).unwrap();
        fs::write(cooked.packs().join("zone_town.spack"), pack(2)).unwrap();
        fs::write(cooked.packs().join(NOTICES), "the fonts' licenses").unwrap();
        ship_documents(&source, &cooked.packs()).unwrap();
        write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
        cooked
    }

    fn packs(&self) -> PathBuf {
        self.dir.path().join("packs")
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("host")
    }
}

fn options(version: u64) -> ReleaseOptions {
    ReleaseOptions {
        version,
        expires: date("2027-06-01").unwrap(),
        min_app_build: 1200,
        successor_keys: None,
        patch_from: None,
    }
}

#[test]
fn a_cook_names_everything_it_ships_and_what_a_patch_may_change() {
    let cooked = Cooked::new("release_names");
    let written = fs::read(cooked.packs().join(manifest::FILE_NAME)).unwrap();
    let manifest = Manifest::read(&written).unwrap();
    assert_eq!(manifest, manifest_of(&cooked.packs(), Cook::Desktop).unwrap());
    let packs: Vec<&str> = manifest.packs.iter().map(|pack| pack.name.as_str()).collect();
    assert_eq!(packs, ["shared", "zone_town"]);
    assert_eq!(manifest.pack("shared").unwrap().size, pack(1).len() as u64);
    let files: Vec<(&str, bool)> =
        manifest.files.iter().map(|file| (file.path.as_str(), file.patchable)).collect();
    assert_eq!(
        files,
        [
            ("NOTICES.txt", true),
            ("documents/game.documents.ron", false),
            ("documents/hud.ron", true),
            ("documents/tuning/targeting.ron", false),
        ]
    );
    assert_eq!(manifest.file("documents/hud.ron").unwrap().hash, *blake3::hash(HUD.as_bytes()).as_bytes());
    assert!(manifest.successor_keys.is_empty() && manifest.version == 0, "a cook's manifest is no release");
    assert_eq!(manifest.cook, "desktop");
    assert_eq!(write_manifest(&cooked.packs(), Cook::Desktop).unwrap(), None, "written only when it changes");

    // Nothing ships unnamed: a stray file beside the packs, or under documents/, stops the cook.
    fs::write(cooked.packs().join("notes.txt"), "mine").unwrap();
    assert!(matches!(write_manifest(&cooked.packs(), Cook::Desktop), Err(ReleaseError::Unknown { .. })));
    fs::remove_file(cooked.packs().join("notes.txt")).unwrap();
    fs::write(cooked.packs().join("documents/extra.ron"), "()").unwrap();
    assert!(matches!(write_manifest(&cooked.packs(), Cook::Desktop), Err(ReleaseError::Unknown { .. })));
    fs::remove_file(cooked.packs().join("documents/extra.ron")).unwrap();
    // Nor does a pack that isn't one.
    fs::write(cooked.packs().join("broken.spack"), "not a pack").unwrap();
    assert!(matches!(write_manifest(&cooked.packs(), Cook::Desktop), Err(ReleaseError::Pack { .. })));
}

/// Finder and Explorer leave files of their own in a folder someone opens. A cook and a release pass over those, by
/// their exact names, and over nothing else.
#[test]
fn what_an_os_leaves_in_the_packs_folder_is_passed_over() {
    let cooked = Cooked::new("os_litter");
    let clean = manifest_of(&cooked.packs(), Cook::Desktop).unwrap();
    for name in [".DS_Store", "Thumbs.db", "desktop.ini"] {
        for folder in [cooked.packs(), cooked.packs().join(SHIPPED_DIR)] {
            fs::write(folder.join(name), "an OS's").unwrap();
            assert_eq!(manifest_of(&cooked.packs(), Cook::Desktop).unwrap(), clean, "{name}");
        }
    }
    assert_eq!(write_manifest(&cooked.packs(), Cook::Desktop).unwrap(), None);
    publish(&cooked.packs(), &cooked.out(), &options(1), &[key(1)]).unwrap();
    let released = fs::read_dir(cooked.out().join("files")).unwrap().count();
    assert_eq!(released, clean.files.len(), "a release holds only what it names");

    for name in [".DS_Store.txt", "._NOTICES.txt", "thumbs"] {
        let path = cooked.packs().join(name);
        fs::write(&path, "someone's").unwrap();
        let refused = manifest_of(&cooked.packs(), Cook::Desktop);
        assert!(matches!(refused, Err(ReleaseError::Unknown { .. })), "{name}: {refused:?}");
        fs::remove_file(path).unwrap();
    }
}

#[test]
fn rebuilding_checks_every_listed_document_before_replacing_the_manifest() {
    let cooked = Cooked::new("missing_documents");
    let packs = cooked.packs();
    let original = fs::read(packs.join(manifest::FILE_NAME)).unwrap();
    for (field, name) in [("targeting", "documents/tuning/targeting.ron"), ("hud", "documents/hud.ron")] {
        let path = packs.join(name);
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        // With `/` between folders, whatever the system writes there.
        let refused = || write_manifest(&packs, Cook::Desktop).unwrap_err().to_string().replace('\\', "/");
        let error = refused();
        assert!(error.contains(name) && error.contains(field), "{error}");
        assert_eq!(fs::read(packs.join(manifest::FILE_NAME)).unwrap(), original);
        fs::write(&path, [bytes.as_slice(), b"\n// \xff"].concat()).unwrap();
        let error = refused();
        assert!(error.contains(name), "{error}");
        assert_eq!(fs::read(packs.join(manifest::FILE_NAME)).unwrap(), original);
        fs::write(path, bytes).unwrap();
    }
}

#[test]
fn a_release_is_signed_and_laid_out_by_hash() {
    let cooked = Cooked::new("release_layout");
    let out = cooked.out();
    let published = publish(&cooked.packs(), &out, &options(5), &[key(7)]).unwrap();
    assert_eq!((published.written, published.kept), (6, 0), "two packs and four files");
    let signed = fs::read(&published.current).unwrap();
    let release = Manifest::verify(&signed, &[public(7)]).expect("signed by the key it was given");
    assert_eq!(release, published.manifest);
    assert_eq!(
        (release.version, release.min_app_build, release.successor_keys.clone()),
        (5, 1200, vec![public(7)])
    );
    assert_eq!(fs::read(out.join("manifests/5.smanifest")).unwrap(), signed);
    let cooked_manifest =
        Manifest::read(&fs::read(cooked.packs().join(manifest::FILE_NAME)).unwrap()).unwrap();
    assert_eq!((&release.packs, &release.files), (&cooked_manifest.packs, &cooked_manifest.files));
    for pack in &release.packs {
        let hosted = out.join("packs").join(format!("{}.spack", hex(&pack.header_hash)));
        assert_eq!(
            fs::read(hosted).unwrap(),
            fs::read(cooked.packs().join(format!("{}.spack", pack.name))).unwrap()
        );
    }
    for file in &release.files {
        assert_eq!(
            fs::read(out.join("files").join(hex(&file.hash))).unwrap(),
            fs::read(cooked.packs().join(&file.path)).unwrap()
        );
    }

    // A host's release only moves forward, and its hashed files are never rewritten.
    assert!(matches!(
        publish(&cooked.packs(), &out, &options(5), &[key(7)]),
        Err(ReleaseError::NotNewer { existing: 5, version: 5, .. })
    ));
    let again = publish(&cooked.packs(), &out, &options(6), &[key(7)]).unwrap();
    assert_eq!((again.written, again.kept), (0, 6), "the same content, a new version");
    assert!(out.join("manifests/5.smanifest").is_file() && out.join("manifests/6.smanifest").is_file());
    let hosted = out.join("packs").join(format!("{}.spack", hex(&release.packs[0].header_hash)));
    fs::write(&hosted, "not what its name says").unwrap();
    assert!(matches!(
        publish(&cooked.packs(), &out, &options(7), &[key(7)]),
        Err(ReleaseError::Collision { .. })
    ));

    // A pack changed after its cook's manifest isn't what that cook released.
    fs::write(cooked.packs().join("zone_town.spack"), pack(3)).unwrap();
    assert!(matches!(
        publish(&cooked.packs(), &cooked.dir.path().join("other"), &options(1), &[key(7)]),
        Err(ReleaseError::Stale { .. })
    ));
}

#[test]
fn a_pack_whose_payload_rotted_after_its_cook_is_never_published() {
    let cooked = Cooked::new("release_rot");
    let path = cooked.packs().join("zone_town.spack");
    let whole = fs::read(&path).unwrap();
    let out = cooked.out();
    // The first and last bytes of the data: the header and the table of contents stay as the manifest has them.
    let data = PackHeader::read(&whole).unwrap().toc_range().end as usize;
    for at in [data, whole.len() - 1] {
        let mut rotted = whole.clone();
        rotted[at] ^= 1;
        fs::write(&path, &rotted).unwrap();
        let error = publish(&cooked.packs(), &out, &options(5), &[key(7)]).unwrap_err();
        assert!(matches!(error, ReleaseError::Corrupt { .. }), "{error}");
        assert!(error.to_string().contains("zone_town.spack"), "{error}");
        assert!(
            !out.join(manifest::FILE_NAME).exists() && !out.join("manifests").exists(),
            "nothing is signed"
        );
    }

    // The pack's own name on the host stays free for the good copy.
    fs::write(&path, &whole).unwrap();
    publish(&cooked.packs(), &out, &options(5), &[key(7)]).unwrap();
    let hash = PackHeader::read(&whole).unwrap().hash();
    assert_eq!(fs::read(out.join("packs").join(format!("{}.spack", hex(&hash)))).unwrap(), whole);
}

/// The exit test's hostile manifest, on a published one: every byte flipped, the file cut at every length,
/// and each refused by a client that trusts its key.
#[test]
fn every_flipped_byte_of_a_published_manifest_is_refused() {
    let cooked = Cooked::new("release_hostile");
    let published = publish(&cooked.packs(), &cooked.out(), &options(1), &[key(7)]).unwrap();
    let bytes = fs::read(&published.current).unwrap();
    for at in 0..bytes.len() {
        let mut hostile = bytes.clone();
        hostile[at] ^= 0x5a;
        assert!(Manifest::verify(&hostile, &[public(7)]).is_err(), "byte {at} passed");
    }
    for len in 0..bytes.len() {
        assert!(Manifest::verify(&bytes[..len], &[public(7)]).is_err(), "cut at {len} passed");
    }
}

/// A rotation's release: signed by the old key and the new, naming the new one for what comes after.
#[test]
fn a_release_can_hand_its_successor_to_a_new_key() {
    let cooked = Cooked::new("release_rotation");
    let rotating = ReleaseOptions { successor_keys: Some(vec![public(8)]), ..options(2) };
    let published = publish(&cooked.packs(), &cooked.out(), &rotating, &[key(7), key(8)]).unwrap();
    let signed = fs::read(&published.current).unwrap();
    assert!(
        Manifest::verify(&signed, &[public(7)]).is_ok() && Manifest::verify(&signed, &[public(8)]).is_ok()
    );
    assert_eq!(published.manifest.successor_keys, [public(8)]);
    assert!(matches!(publish(&cooked.packs(), &cooked.out(), &options(3), &[]), Err(ReleaseError::NoKey)));
}

#[test]
fn the_live_manifest_and_its_archive_find_the_same_blocks_and_architecture() {
    let cooked = Cooked::new("release_live_patch");
    let out = cooked.out();
    let first = publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap();
    // New ID and table, but every block is already on the client.
    fs::write(cooked.packs().join("zone_town.spack"), pack_with_id(2, 3)).unwrap();
    write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
    let measure = |path, to: &str| {
        let patch = ReleaseOptions { patch_from: Some(path), ..options(2) };
        publish(&cooked.packs(), &out.join(to), &patch, &[key(7)]).unwrap().patch.unwrap()
    };
    let live = measure(first.current, "live");
    assert_eq!(live, measure(out.join("manifests/1.smanifest"), "history"));
    assert_eq!(live.from_architecture.as_deref(), Some(std::env::consts::ARCH));
    assert!(live.missing.is_empty());
    assert_eq!(live.changed_packs, 1);
    assert_eq!(live.kinds["texture"].new, 0);
}

/// `--patch-from` over a release of another pack format (M6 K2): refused, saying to ship an app build, with
/// nothing published.
#[test]
fn a_patch_across_pack_formats_is_refused() {
    let cooked = Cooked::new("release_patch_format");
    let out = cooked.out();
    publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap();
    for entry in fs::read_dir(out.join("packs")).unwrap() {
        let path = entry.unwrap().path();
        let mut bytes = fs::read(&path).unwrap();
        bytes[4..8].copy_from_slice(&4u32.to_le_bytes());
        // A new file: the host's may share the cook's.
        fs::remove_file(&path).unwrap();
        fs::write(&path, bytes).unwrap();
    }
    for path in [out.join("manifests/1.smanifest"), out.join(manifest::FILE_NAME)] {
        let patch = ReleaseOptions { patch_from: Some(path), ..options(2) };
        let refused = publish(&cooked.packs(), &out, &patch, &[key(7)]).unwrap_err();
        assert!(matches!(&refused, ReleaseError::PatchOtherFormat { from: 1, found: 4, .. }), "{refused}");
        assert!(refused.to_string().contains("ship this as an app build"), "{refused}");
    }
    assert!(!out.join("manifests/2.smanifest").exists(), "a refused patch publishes nothing");
}

/// `--patch-from`: a patch carries presentation only, and must be what an install of the release it patches
/// takes. Each refusal names what's wrong and writes nothing.
#[test]
fn a_patch_carries_only_what_a_patch_may_and_names_what_it_may_not() {
    let cooked = Cooked::new("release_patch");
    let out = cooked.out();
    publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap();
    let patch = |version: u64| ReleaseOptions {
        patch_from: Some(out.join("manifests/1.smanifest")),
        ..options(version)
    };
    let recook = |path: &str, text: &str, cook: Cook| {
        fs::write(cooked.packs().join(path), text).unwrap();
        write_manifest(&cooked.packs(), cook).unwrap();
    };

    // The simulation's tuning, changed: refused, naming it, with nothing published.
    recook("documents/tuning/targeting.ron", &format!("{TARGETING}\n// retuned\n"), Cook::Desktop);
    let refused = publish(&cooked.packs(), &out, &patch(2), &[key(7)]).unwrap_err();
    assert!(
        matches!(&refused, ReleaseError::NotPatchable { path, from: 1 } if path == "documents/tuning/targeting.ron"),
        "{refused}"
    );
    assert!(refused.to_string().starts_with("documents/tuning/targeting.ron isn't release 1's"), "{refused}");
    assert!(!out.join("manifests/2.smanifest").exists(), "a refused patch publishes nothing");
    // The list of what the simulation reads is the simulation's too.
    recook("documents/tuning/targeting.ron", TARGETING, Cook::Desktop);
    let list = fs::read_to_string(cooked.packs().join(MANIFEST_FILE_PATH)).unwrap();
    recook(MANIFEST_FILE_PATH, &format!("{list}\n"), Cook::Desktop);
    assert!(matches!(
        publish(&cooked.packs(), &out, &patch(2), &[key(7)]),
        Err(ReleaseError::NotPatchable { path, .. }) if path == MANIFEST_FILE_PATH
    ));
    recook(MANIFEST_FILE_PATH, &list, Cook::Desktop);

    // Not something an install of release 1 would take.
    recook("documents/hud.ron", &format!("{HUD}\n// a new HUD\n"), Cook::Desktop);
    assert!(matches!(
        publish(&cooked.packs(), &out, &patch(2), &[key(8)]),
        Err(ReleaseError::PatchNotTrusted { from: 1 })
    ));
    assert!(matches!(
        publish(&cooked.packs(), &out, &patch(1), &[key(7)]),
        Err(ReleaseError::PatchNotNewer { from: 1, version: 1 })
    ));
    // Nor one an app too old for release 1 would take, which may lack what release 1 needed.
    let older = ReleaseOptions { min_app_build: 1199, ..patch(2) };
    let refused = publish(&cooked.packs(), &out, &older, &[key(7)]).unwrap_err();
    assert!(
        matches!(refused, ReleaseError::PatchForOlderApps { from: 1, build: 1199, needs: 1200 }),
        "{refused}"
    );
    assert!(refused.to_string().contains("so give --min-build 1200 or more"), "{refused}");
    assert!(!out.join("manifests/2.smanifest").exists(), "a refused patch publishes nothing");
    write_manifest(&cooked.packs(), Cook::Mobile).unwrap();
    assert!(matches!(
        publish(&cooked.packs(), &cooked.dir.path().join("mobile"), &patch(2), &[key(7)]),
        Err(ReleaseError::PatchOtherCook { from: 1, .. })
    ));
    write_manifest(&cooked.packs(), Cook::Desktop).unwrap();

    // Presentation changed, by a key release 1 trusts: a patch.
    let published = publish(&cooked.packs(), &out, &patch(2), &[key(7)]).unwrap();
    assert_eq!(published.manifest.version, 2);
    let first = Manifest::read(&fs::read(out.join("manifests/1.smanifest")).unwrap()).unwrap();
    let signed = fs::read(&published.current).unwrap();
    assert_eq!(first.accept_successor(&signed, 1_800_000_000, 1200), Ok(published.manifest));
}

/// `--patch-from` counts what an install of the earlier release fetches, as `sapphire_patch` plans it, by
/// the kind of each new block, and says where each release was cooked (M4 S7).
#[test]
fn a_base_patch_neither_fetches_nor_reuses_optional_packs() {
    let cooked = Cooked::new("release_optional");
    let packs = cooked.packs();
    let out = cooked.out();
    publish(&packs, &out, &options(1), &[key(7)]).unwrap();
    let patch = |version| {
        write_manifest(&packs, Cook::Desktop).unwrap();
        let options = ReleaseOptions {
            patch_from: Some(out.join(format!("manifests/{}.smanifest", version - 1))),
            ..options(version)
        };
        publish(&packs, &out, &options, &[key(7)]).unwrap().patch.unwrap()
    };
    let optional = packs.join("vo_ja.spack");
    for version in [2, 3] {
        fs::write(&optional, pack(version + 1)).unwrap();
        let size = patch(u64::from(version));
        assert_eq!(size.total(), size.manifest);
        assert_eq!(size.changed_packs, 0);
    }
    // The base install has none of these blocks, even though the publisher has them.
    fs::rename(optional, packs.join("audio.spack")).unwrap();
    let size = patch(4);
    assert_eq!(size.changed_packs, 1);
    assert!(size.kinds["texture"].new > 0);
}

#[test]
fn a_patch_counts_what_it_moves_by_kind() {
    let cooked = Cooked::new("release_patch_size");
    let out = cooked.out();
    assert!(publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap().patch.is_none());
    let arch = fs::read_to_string(out.join("manifests/1.arch")).unwrap();
    assert_eq!(arch, format!("{}\n", std::env::consts::ARCH), "each release records where it was cooked");
    let patch = |version: u64| ReleaseOptions {
        patch_from: Some(out.join(format!("manifests/{}.smanifest", version - 1))),
        ..options(version)
    };

    // A presentation file changed: the manifest and that file, nothing of the packs.
    fs::write(cooked.packs().join("documents/hud.ron"), format!("{HUD}\n// a new HUD\n")).unwrap();
    write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
    let published = publish(&cooked.packs(), &out, &patch(2), &[key(7)]).unwrap();
    let size = published.patch.expect("a patch's size");
    let hud = fs::metadata(cooked.packs().join("documents/hud.ron")).unwrap().len();
    assert_eq!((size.from, size.version, size.changed_packs, size.tables), (1, 2, 0, 0));
    assert_eq!(size.files, hud);
    assert_eq!(size.manifest, fs::metadata(&published.current).unwrap().len());
    assert_eq!(size.total(), size.manifest + hud);
    assert!(size.kinds.values().all(|kind| kind.new == 0), "{size:?}");
    let packs: u64 = ["shared", "zone_town"]
        .iter()
        .map(|name| fs::metadata(cooked.packs().join(format!("{name}.spack"))).unwrap().len())
        .sum();
    assert!(size.cook_bytes > packs, "the cook is its packs and its files");
    assert_eq!(size.from_architecture.as_deref(), Some(std::env::consts::ARCH));
    // This cook is a few kilobytes, so any edit is a large share of it: only the architecture is judged here.
    let cooked_elsewhere =
        |size: &PatchSize| size.warnings().iter().any(|warning| warning.contains(" was cooked on "));
    assert!(!cooked_elsewhere(&size), "{:?}", size.warnings());

    // A pack whose one texture changed: its header and table, and its new blocks as textures. The whole
    // pack is new, much of this cook, so it's warned of.
    fs::write(cooked.packs().join("zone_town.spack"), pack(3)).unwrap();
    write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
    let size = publish(&cooked.packs(), &out, &patch(3), &[key(7)]).unwrap().patch.unwrap();
    let toc_end = |bytes: &[u8]| PackHeader::read(bytes).unwrap().toc_range().end;
    let pack3 = pack(3);
    assert_eq!((size.changed_packs, size.tables, size.files), (1, toc_end(&pack3), 0));
    let texture = size.kinds["texture"];
    let reader = PackReader::new(&pack3).unwrap();
    let stored: u64 = reader
        .toc()
        .entries()
        .iter()
        .flat_map(|entry| reader.toc().blocks(entry))
        .map(|block| u64::from(block.stored_len))
        .sum();
    assert_eq!(texture.new, stored, "every block of the new texture");
    assert!(texture.cook > texture.new, "the other pack's texture is the cook's too");
    assert!(size.warnings()[0].contains("of its cook over release 2"), "{:?}", size.warnings());
    assert!(!cooked_elsewhere(&size), "{:?}", size.warnings());
    assert!(size.to_string().contains("\n  texture "), "{size}");

    // Release 3 cooked on another architecture, by its record: release 4 is warned of, though it moves
    // nothing but its manifest. A release published before the record says so, and isn't.
    let other = if std::env::consts::ARCH == "x86_64" { "aarch64" } else { "x86_64" };
    fs::write(out.join("manifests/3.arch"), format!("{other}\n")).unwrap();
    let size = publish(&cooked.packs(), &out, &patch(4), &[key(7)]).unwrap().patch.unwrap();
    assert_eq!(size.total(), size.manifest);
    let warnings = size.warnings();
    let wanted = format!("release 3 was cooked on {other} and release 4 on {}", std::env::consts::ARCH);
    assert!(warnings.iter().any(|warning| warning.starts_with(&wanted)), "{warnings:?}");
    fs::remove_file(out.join("manifests/4.arch")).unwrap();
    let size = publish(&cooked.packs(), &out, &patch(5), &[key(7)]).unwrap().patch.unwrap();
    assert!(!cooked_elsewhere(&size) && size.to_string().contains("release 4 records no architecture"));

    // An earlier release's pack missing from the host counts whole, and is named.
    let hosted = out.join("packs").join(format!("{}.spack", hex(&PackHeader::read(&pack3).unwrap().hash())));
    fs::remove_file(hosted).unwrap();
    let size = publish(&cooked.packs(), &out, &patch(6), &[key(7)]).unwrap().patch.unwrap();
    assert!(size.warnings().iter().any(|warning| warning.contains("packs zone_town aren't in the host")));
}

#[test]
fn keys_come_from_the_environment_and_are_never_echoed() {
    assert!(matches!(keys_from_env(None), Err(ReleaseError::NoKey)));
    assert!(matches!(keys_from_env(Some("  ")), Err(ReleaseError::NoKey)));
    let seed = "07".repeat(32);
    let keys = keys_from_env(Some(&format!("{seed}, {}", "08".repeat(32)))).unwrap();
    assert_eq!(
        keys.iter().map(|key| key.verifying_key().to_bytes()).collect::<Vec<_>>(),
        [public(7), public(8)]
    );
    let secret = format!("{}zz", "ab".repeat(31));
    let refused = keys_from_env(Some(&format!("{seed},{secret}"))).unwrap_err();
    assert!(matches!(refused, ReleaseError::BadKey { index: 1 }));
    assert!(!refused.to_string().contains("abab"), "{refused}");
    assert!(keys_from_env(Some(&format!("+{}", "0".repeat(63)))).is_err());

    assert_eq!(public_keys(&hex(&public(8))).unwrap(), [public(8)]);
    assert!(matches!(public_keys("00"), Err(ReleaseError::BadSuccessorKey { index: 0 })));
}

/// M4 X4: keys from fixed seeds only, in a directory of the test's own.
#[test]
fn a_key_file_is_written_once_and_read_back_as_its_public_half() {
    let dir = TempDir::new("release_key_file");
    let path = dir.path().join("release.key");
    assert_eq!(write_key_file(&path, &key(9)).unwrap(), public(9));
    let text = fs::read_to_string(&path).unwrap();
    assert_eq!(text, format!("{}\n", "09".repeat(32)), "the seed as SAPPHIRE_RELEASE_KEY takes it");
    assert_eq!(keys_from_env(Some(&text)).unwrap()[0].verifying_key().to_bytes(), public(9));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "its owner's alone");
    }
    assert_eq!(public_key_of_file(&path).unwrap(), public(9));
    assert_eq!(public_key_hex(&public(9)), hex(&public(9)));
    assert_eq!(public_keys(&public_key_hex(&public(9))).unwrap(), [public(9)], "what --next-keys takes");

    // Never over a key that's there, a new one's or another; a new one refuses before it makes a seed.
    assert!(matches!(write_key_file(&path, &key(10)), Err(ReleaseError::KeyFileExists { .. })));
    assert!(matches!(new_key_file(&path), Err(ReleaseError::KeyFileExists { .. })));
    assert_eq!(public_key_of_file(&path).unwrap(), public(9), "the file is as it was");

    // A file that isn't a key says nothing of what it holds.
    let wrong = dir.path().join("wrong.key");
    fs::write(&wrong, format!("{}zz\n", "cd".repeat(31))).unwrap();
    let refused = public_key_of_file(&wrong).unwrap_err();
    assert!(matches!(refused, ReleaseError::BadKeyFile { .. }));
    assert!(!refused.to_string().contains("cdcd"), "{refused}");
    fs::write(&wrong, [0xff, 0xfe, 0x00]).unwrap();
    assert!(matches!(public_key_of_file(&wrong), Err(ReleaseError::BadKeyFile { .. })));
    assert!(matches!(public_key_of_file(&dir.path().join("none.key")), Err(ReleaseError::Io { .. })));
}

#[test]
fn dates_are_utc_midnights() {
    assert_eq!(date("1970-01-01").unwrap(), 0);
    assert_eq!(date("2000-03-01").unwrap(), 951_868_800);
    assert_eq!(date("2024-02-29").unwrap(), 1_709_164_800);
    assert_eq!(date("2027-06-01").unwrap(), 1_811_808_000);
    for bad in [
        "2023-02-29",
        "2027-13-01",
        "2027-00-10",
        "2027-5-01",
        "27-05-01",
        "2027-05-01T00",
        "1969-12-31",
        "2027+05-01",
    ] {
        assert!(matches!(date(bad), Err(ReleaseError::BadDate(_))), "{bad}");
    }
}

/// An install takes a release until its expiry, that second not included.
#[test]
fn a_release_that_expired_is_refused() {
    let options = options(4);
    options.check_expiry(options.expires - 1).unwrap();
    for now in [options.expires, options.expires + 1] {
        assert!(matches!(options.check_expiry(now), Err(ReleaseError::Expired { version: 4 })));
    }
}

#[test]
fn only_clips_the_stock_program_plays_are_protected() {
    use sapphire_assets::clip::{Clip, DEFAULT_RATE, PackedRotation, RotationTrack};

    let cooked = Cooked::new("fixed_program");
    let graph = crate::anim_graph::compile(include_bytes!(
        "../../../../content/lookdev/character/character.animgraph.ron"
    ))
    .unwrap();
    let played = graph.for_fixed_step().clip_ids().next().unwrap();
    let clip = |id, changed| {
        let rotation = if changed { [0., 0.6, 0., 0.8] } else { [0., 0., 0., 1.] };
        let clip = Clip {
            name: "idle".to_owned(),
            skeleton: Some(AssetId::from_bytes([3; 16])),
            joint_count: 1,
            rate: DEFAULT_RATE,
            ticks: 30,
            rotations: vec![RotationTrack { joint: 0, count: 2, first: 0 }],
            rotation_ticks: vec![0, 30],
            rotation_keys: vec![PackedRotation::encode([0., 0., 0., 1.]), PackedRotation::encode(rotation)],
            ..Clip::default()
        };
        PackAsset::encode(id, AssetKind::Clip, Codec::Zstd, &clip.to_cooked().unwrap(), vec![], 3).unwrap()
    };
    let cook = |body, npc| {
        let assets = vec![
            PackAsset::encode(
                fixed::HERO_GRAPH,
                AssetKind::AnimGraph,
                Codec::Zstd,
                &graph.to_cooked().unwrap(),
                graph.clip_ids().collect(),
                3,
            )
            .unwrap(),
            clip(played, body),
            clip(AssetId::from_bytes([4; 16]), npc),
        ];
        fs::write(cooked.packs().join("shared.spack"), write_pack(assets).unwrap()).unwrap();
        write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
    };
    cook(false, false);
    let out = cooked.out();
    let release = publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap();
    assert!(!release.manifest.file(fixed::FILE).unwrap().patchable);
    let record = fs::read_to_string(cooked.packs().join(fixed::FILE)).unwrap();
    assert!(unhex(&record).is_some());
    cook(false, true);
    let patch = |version| ReleaseOptions {
        patch_from: Some(out.join(format!("manifests/{}.smanifest", version - 1))),
        ..options(version)
    };
    publish(&cooked.packs(), &out, &patch(2), &[key(7)]).unwrap();
    cook(true, true);
    assert!(matches!(
        publish(&cooked.packs(), &out, &patch(3), &[key(7)]),
        Err(ReleaseError::NotPatchable { path, .. }) if path == fixed::FILE
    ));
    assert!(!out.join("manifests/3.smanifest").exists());
}

/// A patch that changes a move set or an enemy's mind is refused, since the app plays its compiled-in one; an
/// enemy's look ships.
#[test]
fn a_patch_of_moves_or_an_enemys_mind_is_refused_and_its_look_ships() {
    use sapphire_moves::{EnemyDocument, MoveSetDocument};

    let cooked = Cooked::new("release_compiled_in");
    let out = cooked.out();
    let document = include_str!("../../../../crates/sapphire_moves/test_content/slice.enemy.ron");
    let moves = MoveSetDocument::parse(include_str!(
        "../../../../crates/sapphire_moves/test_content/slice.moves.ron"
    ))
    .unwrap();
    let ids = [AssetId::from_bytes([5; 16]), AssetId::from_bytes([6; 16])];
    let cook = |set: &[u8], enemy: &str| {
        let enemy = EnemyDocument::parse(enemy).unwrap().compile(&moves).unwrap().to_cooked().unwrap();
        let asset =
            |id, kind, bytes: &[u8]| PackAsset::encode(id, kind, Codec::Zstd, bytes, vec![], 3).unwrap();
        let assets = vec![asset(ids[0], AssetKind::MoveSet, set), asset(ids[1], AssetKind::Enemy, &enemy)];
        fs::write(cooked.packs().join("shared.spack"), write_pack(assets).unwrap()).unwrap();
        write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
    };
    let edited = |from: &str, to: &str| {
        assert_eq!(document.matches(from).count(), 1, "{from}");
        document.replace(from, to)
    };
    let set = moves.compile().unwrap().to_cooked().unwrap();
    cook(&set, document);
    publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap();
    let patch =
        |version| ReleaseOptions { patch_from: Some(out.join("manifests/1.smanifest")), ..options(version) };
    // Only its bytes' digests are compared, so any others stand for an edited set's.
    let retimed = [&set[..], &[0]].concat();
    for (set, enemy, id) in [
        (&retimed[..], document.to_owned(), ids[0]),
        (&set[..], edited("patience: (min: 2, max: 6)", "patience: (min: 3, max: 6)"), ids[1]),
    ] {
        cook(set, &enemy);
        let refused = publish(&cooked.packs(), &out, &patch(2), &[key(7)]).unwrap_err();
        let named = format!("{id} in shared isn't release 1's");
        let refused = refused.to_string();
        assert!(refused.contains(&named) && refused.contains("ship it as an app build"), "{refused}");
        assert!(!out.join("manifests/2.smanifest").exists(), "a refused patch publishes nothing");
    }
    cook(&set, &edited("framed_radius: 0.45", "framed_radius: 0.5"));
    publish(&cooked.packs(), &out, &patch(2), &[key(7)]).unwrap();
}

/// A shipping app holds the conditions it was made with and no compiler, so a patch with any other is refused,
/// changed or new, while a dialogue's lines ship.
#[test]
fn a_patch_of_a_dialogues_conditions_is_refused_and_its_lines_ship() {
    use sapphire_dialogue::{DialogueDocument, FlagRegistry};

    let cooked = Cooked::new("release_conditions");
    let out = cooked.out();
    let registry = FlagRegistry::from_ron(include_str!("../../../../content/flags.ron")).unwrap();
    let document = include_str!("../../../../content/dialogue/ward_guide.dialogue.ron");
    let edited = |from: &str, to: &str| {
        assert_eq!(document.matches(from).count(), 1, "{from}");
        document.replace(from, to)
    };
    let id = |seed| AssetId::from_bytes([seed; 16]);
    let cook = |dialogues: &[(AssetId, &str)]| {
        let assets = dialogues.iter().map(|&(id, text)| {
            let dialogue = DialogueDocument::from_ron(text).unwrap().cook(&registry, |_| Ok(())).unwrap();
            let bytes = dialogue.to_cooked().unwrap();
            PackAsset::encode(id, AssetKind::Dialogue, Codec::Zstd, &bytes, vec![], 3).unwrap()
        });
        fs::write(cooked.packs().join("shared.spack"), write_pack(assets.collect()).unwrap()).unwrap();
        write_manifest(&cooked.packs(), Cook::Desktop).unwrap();
    };
    let patch = |version, from: &str| ReleaseOptions {
        patch_from: Some(out.join(format!("manifests/{from}.smanifest"))),
        ..options(version)
    };
    cook(&[(id(5), document)]);
    publish(&cooked.packs(), &out, &options(1), &[key(7)]).unwrap();

    let changed = edited("flag.ward_lit == 0", "flag.ward_lit < 1");
    for (dialogues, named) in
        [(vec![(id(5), &changed[..])], id(5)), (vec![(id(5), document), (id(6), &changed)], id(6))]
    {
        cook(&dialogues);
        let refused = publish(&cooked.packs(), &out, &patch(2, "1"), &[key(7)]).unwrap_err().to_string();
        assert!(
            refused.contains(&format!("the dialogue {named} in shared has conditions"))
                && refused.contains("ship it as an app build"),
            "{refused}"
        );
        assert!(!out.join("manifests/2.smanifest").exists(), "a refused patch publishes nothing");
    }

    // Another line, a dialogue that asks nothing, and one that asks what the first does.
    let reworded = edited("dialogue-guide-farewell", "dialogue-guide-thanks");
    let plain = r#"(type: "sapphire::dialogue::DialogueDocument", version: 2, data: (start: "a", nodes: [
        (name: "a", say: (speaker: "dialogue-guide-name", line: "dialogue-guide-greet"))]))"#;
    cook(&[(id(5), &reworded), (id(6), plain), (id(7), document)]);
    publish(&cooked.packs(), &out, &patch(2, "1"), &[key(7)]).unwrap();

    // With the earlier release's pack gone, nothing says the app has these.
    let shared = Manifest::read(&fs::read(out.join("manifests/2.smanifest")).unwrap()).unwrap();
    let shared = shared.packs.iter().find(|pack| pack.name == "shared").unwrap().header_hash;
    fs::remove_file(patch_size::hosted_pack(&out, &shared)).unwrap();
    let refused = publish(&cooked.packs(), &out, &patch(3, "2"), &[key(7)]).unwrap_err();
    assert!(matches!(refused, ReleaseError::Conditions { .. }), "{refused}");
}
