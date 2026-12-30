//! The shipped characters and all their clips, cooked as they ship but for their materials: what `body_profiles.rs`,
//! `contact_poses.rs` and `powered_reactions.rs` hold. A body's limits come from every clip on its skeleton, so a tree
//! with fewer clips cooks other bodies.

#![allow(dead_code, reason = "each test uses its own part")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::{env, fs, process};

use sapphire_pipeline::cook::{self, Cook, CookOptions, CookReport};
use sapphire_pipeline::meta::{self, ImportSettings, sidecar_path};
use sapphire_pipeline::physique::document_path;
use sapphire_serialize::cooked::AlignedVec;

/// A folder of its own under the system's, gone when this is.
pub struct TestDir(pub PathBuf);

impl TestDir {
    pub fn new(name: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("sapphire_{name}_{}_{unique}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("a temp dir");
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The repository's `content/`.
pub fn content() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("tools/<crate>").join("content")
}

/// `bytes` where a cooked file may be read from.
pub fn aligned(bytes: &[u8]) -> AlignedVec {
    let mut aligned = AlignedVec::with_capacity(bytes.len());
    aligned.extend_from_slice(bytes);
    aligned
}

/// Every file under `dir`, past hidden folders, in path order.
pub fn files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|entry| entry.unwrap().path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            if !path.file_name().unwrap().to_str().unwrap().starts_with('.') {
                files_under(&path, out);
            }
        } else {
            out.push(path);
        }
    }
}

/// Copies the model or clip source at `relative` under `content/` to the same place in `tree`: its sidecar without
/// materials, merge groups and budget, so that it cooks alone, and its documents with it. It cooks even if the
/// shipped game leaves it out.
pub fn copy_source(relative: &str, tree: &Path) -> PathBuf {
    let source = content().join(relative);
    let mut sidecar = meta::read(&sidecar_path(&source)).unwrap();
    let mesh = match &mut sidecar.importer {
        ImportSettings::Vrm(settings) => Some(&mut settings.mesh),
        ImportSettings::Gltf(settings) => Some(settings),
        _ => None,
    };
    if let Some(settings) = mesh {
        settings.materials.clear();
        settings.merge.clear();
    }
    sidecar.budget = None;
    sidecar.cook = true;
    let model = tree.join(relative);
    fs::create_dir_all(model.parent().unwrap()).unwrap();
    fs::copy(&source, &model).unwrap();
    fs::write(sidecar_path(&model), sapphire_serialize::to_ron(&sidecar).unwrap()).unwrap();
    for document in [document_path, sapphire_pipeline::ragdoll::document_path] {
        if document(&source).is_file() {
            fs::copy(document(&source), document(&model)).unwrap();
        }
    }
    model
}

/// Where the characters are.
const CHARACTERS: [&str; 5] = [
    "ambient",
    "combat",
    "lookdev/character",
    "third_party/kaykit_character_animations",
    "third_party/vrm1_constraint_twist_sample",
];

/// A tree of every character's mesh and every clip in `content/`, as [`copy_source`] copies them.
pub fn characters() -> TestDir {
    let tree = TestDir::new("characters");
    let content = content();
    let mut files = Vec::new();
    files_under(&content, &mut files);
    for path in files {
        let relative = path.strip_prefix(&content).unwrap().to_str().unwrap().replace('\\', "/");
        let ends = |ends: &[&str]| ends.iter().any(|end| relative.ends_with(end));
        let character = || CHARACTERS.iter().any(|dir| path.starts_with(content.join(dir)));
        if ends(&[".vrma", ".bvh", ".keypose.ron"]) || ends(&[".glb", ".vrm"]) && character() {
            copy_source(&relative, &tree.0);
        }
    }
    tree
}

/// Cooks `tree` into `out`, as `cargo xtask content` does.
pub fn cook_tree(
    tree: &Path,
    out: &Path,
    cache: Option<&Path>,
    cook: Cook,
) -> Result<CookReport, cook::CookError> {
    cook::cook_dir(tree, out, &CookOptions { cook, cache, locked: true, editor: false })
}
