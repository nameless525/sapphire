//! The crate's rules, held in place by reading its own files.

use std::fs;
use std::path::Path;

fn crate_file(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).expect(path)
}

/// No engine type leaks Jolt: an upgrade or another library touches only this crate.
#[test]
fn no_public_item_names_the_library() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = [src.clone(), src.join("native")].map(|folder| fs::read_dir(folder).expect("a folder"));
    for entry in files.into_iter().flatten() {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            continue;
        }
        let text = fs::read_to_string(&path).expect("a source file");
        for (number, line) in text.lines().enumerate() {
            let line = line.trim_start();
            if line.starts_with("pub ") {
                let names = |library| line.to_ascii_lowercase().contains(library);
                assert!(
                    !names("jolt") && !names("sys::") && !names("native"),
                    "{}:{}: a public item names the library: {line}",
                    path.display(),
                    number + 1
                );
            }
        }
    }
}

/// `parry3d`'s and Rapier's `enhanced-determinism` would change glam for the whole process (M2 D3). Besides this
/// reading of the manifests, `lib.rs` asserts glam's layouts at compile time, so a build where any crate turned
/// the feature on doesn't compile.
#[test]
fn the_manifest_never_asks_for_enhanced_determinism() {
    for path in ["../../Cargo.toml", "Cargo.toml", "../sapphire_colliders/Cargo.toml"] {
        for line in crate_file(path).lines().filter(|line| !line.trim_start().starts_with('#')) {
            assert!(
                !line.contains("enhanced-determinism") && !line.contains("rapier"),
                "{path} asks for it again: {line}"
            );
        }
    }
}
