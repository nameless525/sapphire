//! `third_party/jolt` is what upstream shipped plus the patches its lock names, and the build script's patch
//! reader changes exactly what a patch says or nothing.

#[path = "../build/patch.rs"]
mod patch;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

fn vendored() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/jolt")
}

fn sha256(bytes: &[u8]) -> String {
    patch::hex(&Sha256::digest(bytes))
}

/// Every file under `dir`, by its path from `root` with forward slashes.
fn files(root: &Path, dir: &Path, found: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(root, &path, found);
        } else {
            let name = path.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
            // Finder's, which git ignores.
            if !name.ends_with(".DS_Store") {
                found.insert(name, fs::read(&path).unwrap());
            }
        }
    }
}

#[test]
fn the_source_is_upstreams_byte_for_byte() {
    let root = vendored();
    let mut found = BTreeMap::new();
    files(&root, &root.join("Jolt"), &mut found);
    found.insert("LICENSE".into(), fs::read(root.join("LICENSE")).unwrap());

    let sums = fs::read_to_string(root.join("SHA256SUMS")).unwrap();
    let listed: BTreeMap<&str, &str> =
        sums.lines().map(|line| line.split_once("  ").unwrap()).map(|(sum, name)| (name, sum)).collect();
    assert!(listed.len() > 400, "{} files listed", listed.len());
    for (name, bytes) in &found {
        let sum = listed.get(name.as_str());
        assert_eq!(sum, Some(&sha256(bytes).as_str()), "{name} was edited or added: changes go in patches/");
    }
    for name in listed.keys() {
        assert!(found.contains_key(*name), "{name} is gone");
    }
}

/// The locked patches, applied as the build applies them, to a copy of the files they name.
#[test]
fn the_locked_patches_apply_and_change_what_they_name() {
    let tree = scratch("locked");
    let mut before = BTreeMap::new();
    files(&vendored(), &vendored().join("Jolt"), &mut before);
    for (name, bytes) in &before {
        write(&tree.join(name), bytes);
    }
    let mut changed = patch::apply_locked(&vendored().join("patches"), &tree).unwrap();
    changed.sort();
    assert_eq!(
        changed,
        [
            "Jolt/Core/FixedSizeFreeList.h",
            "Jolt/Core/FixedSizeFreeList.inl",
            "Jolt/Math/Vec3.cpp",
            "Jolt/Math/Vec3.h",
            "Jolt/Physics/Body/BodyManager.cpp",
            "Jolt/Physics/Character/CharacterVirtual.cpp",
            "Jolt/Physics/Collision/BroadPhase/BroadPhaseQuadTree.cpp",
            "Jolt/Physics/Collision/BroadPhase/BroadPhaseQuadTree.h",
            "Jolt/Physics/Collision/BroadPhase/QuadTree.cpp",
            "Jolt/Physics/Collision/BroadPhase/QuadTree.h",
            "Jolt/Physics/Collision/NarrowPhaseQuery.cpp",
            "Jolt/Physics/Collision/Shape/CapsuleShape.cpp",
            "Jolt/Physics/Collision/Shape/ConvexShape.cpp",
            "Jolt/Physics/Collision/Shape/ConvexShape.h",
            "Jolt/Physics/Collision/Shape/CylinderShape.cpp",
            "Jolt/Physics/Collision/Shape/SphereShape.cpp",
            "Jolt/Physics/Constraints/ContactConstraintManager.cpp",
            "Jolt/Physics/Constraints/ContactConstraintManager.h",
            "Jolt/Physics/PhysicsSystem.cpp",
            "Jolt/Physics/PhysicsSystem.h",
            "Jolt/Physics/Vehicle/VehicleCollisionTester.cpp",
        ]
    );
    let mut after = BTreeMap::new();
    files(&tree, &tree.join("Jolt"), &mut after);
    for (name, bytes) in &before {
        assert_eq!(after[name] != *bytes, changed.contains(name), "{name}");
    }
    fs::remove_dir_all(&tree).unwrap();
}

const SOURCE: &str = "one\ntwo\nthree\nfour\nfive\n";
const PATCH: &str = "diff --git a/f.txt b/f.txt\nindex 1..2 100644\n--- a/f.txt\n+++ b/f.txt\n\
                     @@ -1,3 +1,3 @@ context\n one\n-two\n+2\n three\n@@ -5 +5,2 @@\n five\n+six\n";

fn apply(patch: &str, source: &str) -> Result<String, String> {
    patch::parse(patch)?[0].apply(source)
}

#[test]
fn a_patch_fits_line_for_line_or_not_at_all() {
    assert_eq!(apply(PATCH, SOURCE).unwrap(), "one\n2\nthree\nfour\nfive\nsix\n");
    // A line down, which `patch` would find: nothing is searched for.
    assert!(apply(PATCH, &format!("zero\n{SOURCE}")).unwrap_err().contains("f.txt:1"));
    assert!(apply(PATCH, &SOURCE.replace("three", "3")).unwrap_err().contains("expects `three`"));
    assert!(apply(PATCH, &SOURCE.replace("two\n", "two \n")).unwrap_err().contains("expects `two`"));
    assert!(apply(PATCH, "one\ntwo\nthree\n").is_err(), "the file ends early");
    assert!(apply(PATCH, &SOURCE.replace('\n', "\r\n")).is_err(), "a checkout that converted line endings");
    for broken in [
        PATCH.replace("-1,3 +1,3", "-1,4 +1,3"),
        PATCH.replace("-5 +5,2", "-5 +6,2"),
        PATCH.replace("+++ b/f.txt", "+++ b/g.txt"),
        PATCH.replace("a/f.txt\n+++ b/f.txt", "a/../f.txt\n+++ b/../f.txt"),
        PATCH.replace("+six\n", ""),
        PATCH.replace("diff --git", "rename from"),
        String::new(),
    ] {
        assert!(apply(&broken, SOURCE).is_err(), "{broken}");
    }
}

#[test]
fn only_the_locked_patches_are_applied() {
    let root = scratch("lock");
    let (patches, tree) = (root.join("patches"), root.join("tree"));
    let reset = |lock: &str| {
        write(&tree.join("f.txt"), SOURCE.as_bytes());
        write(&patches.join("a.patch"), PATCH.as_bytes());
        write(&patches.join("patches.lock"), lock.as_bytes());
    };
    let lock = format!("{}  a.patch\n", sha256(PATCH.as_bytes()));

    reset(&lock);
    assert_eq!(patch::apply_locked(&patches, &tree).unwrap(), ["f.txt"]);
    reset(&lock);
    write(&patches.join("a.patch"), PATCH.replace("+2", "+two!").as_bytes());
    assert!(patch::apply_locked(&patches, &tree).unwrap_err().contains("isn't the patch in patches.lock"));
    reset("");
    assert!(patch::apply_locked(&patches, &tree).unwrap_err().contains("isn't in patches.lock"));
    fs::remove_dir_all(&root).unwrap();
}

fn scratch(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("jolt_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}
