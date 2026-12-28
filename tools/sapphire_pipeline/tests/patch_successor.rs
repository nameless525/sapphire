//! The patch rehearsal's releases (`examples/patch_successor.rs`, exit test 8) made from a tiny cook: a pack cut
//! into two parts, and a successor that differs from it in one part and one document, which publishes as its patch.

#[allow(dead_code, reason = "its `main` is the example's")]
#[path = "../examples/patch_successor.rs"]
mod patch_successor;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ed25519_dalek::SigningKey;
use sapphire_assets::manifest::{self, Manifest};
use sapphire_assets::pack::{Codec, PackAsset, PackReader, write_pack};
use sapphire_assets::texture_level::TextureLevel;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_pipeline::cook::Cook;
use sapphire_pipeline::pack::ZSTD_LEVEL;
use sapphire_pipeline::release::{ReleaseOptions, publish, write_manifest};

const PACK: &str = "zone_small";

/// Bytes that don't compress, from `seed`.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn id(n: u64) -> AssetId {
    AssetId::from_bytes(*blake3::hash(&n.to_le_bytes()).as_bytes().first_chunk().expect("16 bytes"))
}

/// Six textures, four of them with two levels, as one pack: about 1.5 MiB.
fn whole_pack() -> Vec<u8> {
    let stored = |id, kind, len, seed| {
        PackAsset::encode(id, kind, Codec::Zstd, &noise(len, seed), Vec::new(), ZSTD_LEVEL).expect("encodes")
    };
    let mut assets = Vec::new();
    for n in 0..6 {
        assets.push(stored(id(n), AssetKind::Texture, 20_000, n));
        for level in 0..if n < 4 { 2 } else { 0 } {
            let seed = 100 + n * 10 + u64::from(level);
            assets.push(stored(TextureLevel::id(id(n), level), AssetKind::TextureLevel, 150_000, seed));
        }
    }
    write_pack(assets).expect("packs")
}

/// The files of `dir`, by their paths in it, but its manifest.
fn files(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).expect("a folder") {
            let path = entry.expect("an entry").path();
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_none_or(|extension| extension != "smanifest") {
                found.insert(
                    path.strip_prefix(dir).expect("under it").to_owned(),
                    fs::read(&path).expect("reads"),
                );
            }
        }
    }
    found
}

#[test]
fn a_successor_changes_one_part_and_one_document_and_publishes_as_a_patch() {
    for cook in Cook::ALL {
        check_successor(cook);
    }
}

fn check_successor(cook: Cook) {
    let scratch = Path::new(env!("CARGO_TARGET_TMPDIR")).join("patch_successor").join(cook.name());
    let _ = fs::remove_dir_all(&scratch);
    let (first, second, host) = (scratch.join("first"), scratch.join("second"), scratch.join("host"));
    let content = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content");
    let documents = [
        "documents/game.documents.ron",
        "documents/game.flow.ron",
        "documents/flags.ron",
        patch_successor::DOCUMENT,
    ];
    for dir in [&first, &second] {
        fs::create_dir_all(dir.join("documents/ui")).expect("makes the cook");
        for document in documents {
            let from = content.join(document.strip_prefix("documents/").expect("a shipped path"));
            fs::copy(&from, dir.join(document)).expect("a shipped document");
        }
        fs::write(dir.join(format!("{PACK}.spack")), whole_pack()).expect("writes the pack");
    }
    let run = |mode, dir: &Path, cap: u64| {
        patch_successor::run(&[mode, dir.to_str().expect("UTF-8"), PACK, &cap.to_string()])
    };

    let before = files(&first);
    assert!(run("edit", &first, whole_pack().len() as u64).is_err());
    assert_eq!(files(&first), before, "no edit without a target manifest");
    for dir in [&first, &second] {
        write_manifest(dir, cook).expect("the cook's original manifest");
    }
    let target = |dir: &Path| {
        let bytes = fs::read(dir.join(manifest::FILE_NAME)).unwrap();
        Manifest::read(&bytes).unwrap().cook
    };

    // Just under the whole pack: the cut's fewest buckets, two, each with room.
    let cap = whole_pack().len() as u64 - 1;
    run("cut", &first, cap).expect("cuts the release");
    assert_eq!(target(&first), cook.name());
    let parts = [format!("{PACK}.spack"), format!("{PACK}.1.spack")].map(PathBuf::from);
    let released = files(&first);
    let packs: Vec<&PathBuf> = released
        .keys()
        .filter(|path| path.extension().is_some_and(|extension| extension == "spack"))
        .collect();
    assert_eq!(packs, [&parts[1], &parts[0]], "two parts");

    run("cut", &second, cap).expect("cuts the successor's base");
    assert_eq!(files(&second), released, "the same cook cuts to the same bytes");
    run("edit", &second, cap).expect("edits");
    assert_eq!(target(&second), cook.name());
    let successor = files(&second);
    assert!(successor.keys().eq(released.keys()), "no file comes or goes");
    let changed: Vec<&PathBuf> =
        released.iter().filter(|(path, bytes)| successor[*path] != **bytes).map(|(path, _)| path).collect();
    assert_eq!(changed.len(), 2, "{changed:?}");
    assert!(changed.contains(&&PathBuf::from(patch_successor::DOCUMENT)), "{changed:?}");

    // The part that changed holds the edited texture and both its levels, the rest of it as it was.
    let part = *changed.iter().find(|path| parts.contains(path)).expect("one part");
    let hashes = |bytes: &[u8]| -> BTreeMap<AssetId, [u8; 32]> {
        let reader = PackReader::new(bytes).expect("a part");
        reader.toc().entries().iter().map(|entry| (entry.id, entry.hash)).collect()
    };
    let (before, after) = (hashes(&released[part]), hashes(&successor[part]));
    assert!(before.keys().eq(after.keys()), "the same assets");
    let edited: Vec<AssetId> = before.keys().filter(|id| before[id] != after[id]).copied().collect();
    let texture = (0..4).map(id).find(|texture| edited.contains(texture)).expect("a texture with levels");
    assert_eq!(edited.len(), 3, "{edited:?}");
    assert!((0..2).all(|level| edited.contains(&TextureLevel::id(texture, level))), "{edited:?}");

    // And it's a patch a client would take, of that part's tables and the edited blocks.
    let keys = [SigningKey::from_bytes(&[7; 32])];
    let options = |version, patch_from| ReleaseOptions {
        version,
        expires: 4_000_000_000,
        min_app_build: 0,
        successor_keys: None,
        patch_from,
    };
    publish(&first, &host, &options(1, None), &keys).expect("publishes the release");
    let from = host.join("manifests/1.smanifest");
    let patch = publish(&second, &host, &options(2, Some(from)), &keys).expect("publishes the patch");
    let size = patch.patch.expect("a patch's size");
    assert_eq!(size.changed_packs, 1);
    let blocks: u64 = size.kinds.values().map(|kind| kind.new).sum();
    assert!(
        (320_000..340_000).contains(&blocks),
        "the texture's 20,000 bytes and its levels' 300,000: {blocks}"
    );

    assert!(patch_successor::run(&["edit", "nowhere", PACK]).is_err(), "a cook that isn't there is an error");
    assert!(patch_successor::run(&["edit"]).is_err(), "and so are arguments that aren't its own");
    fs::remove_dir_all(&scratch).expect("cleans up");
}

/// No install would take it, so the command stops before it signs or writes anything.
#[test]
fn the_release_command_refuses_a_day_already_past() {
    let run = std::process::Command::new(env!("CARGO_BIN_EXE_sapphire_pipeline"))
        .args(["release", "--packs", "no-such-packs", "--out", "no-such-host", "--release-version", "2"])
        .args(["--expires", "2020-01-01", "--min-build", "1"])
        .env("SAPPHIRE_RELEASE_KEY", "07".repeat(32))
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success() && said.contains("would be expired already"), "{said}");
}
