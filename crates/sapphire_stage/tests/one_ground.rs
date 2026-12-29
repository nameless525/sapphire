//! Presentation has one ground, the scene's: nobody else keeps a physics world to ask.

use std::path::{Path, PathBuf};

fn sources(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap_or_else(|error| panic!("{}: {error}", folder.display())) {
        let path = entry.expect("it lists").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// A shared world is how each user of the ground once kept its own, and each then had to be told when it changed. A
/// source that needs surfaces asks the `Ground` it's handed.
#[test]
fn nobody_in_presentation_shares_a_physics_world() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).expect("the workspace");
    let mut files = Vec::new();
    for part in ["crates/sapphire_stage", "crates/sapphire_camera", "crates/sapphire_cues", "game", "apps"] {
        sources(&root.join(part), &mut files);
    }
    assert!(files.len() > 100, "{} files: they've moved", files.len());
    let mut shared = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("it reads");
        let keeps = |line: &str| {
            ["Arc<", "Rc<"].iter().any(|kept| {
                line.split(kept).skip(1).any(|of| {
                    of.starts_with("PhysicsWorld>") || of.starts_with("sapphire_physics::PhysicsWorld>")
                })
            })
        };
        let lines = text.lines().enumerate().filter(|(_, line)| keeps(line));
        shared.extend(lines.map(|(at, line)| format!("{}:{}: {}", file.display(), at + 1, line.trim())));
    }
    assert!(shared.is_empty(), "ask the scene's `Ground` instead:\n{}", shared.join("\n"));
}
