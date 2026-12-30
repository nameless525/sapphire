//! Holds the nightly packages' workflow (M4 I2) to what packaging reads: a pull request runs
//! `.github/workflows/packages.yml` when it touches a file that `cargo xtask package` reads or that builds
//! the game for a package, and only then, since five shipping builds with fat LTO cost an hour of runners.
//!
//! Its selector’s filters must cover every repository file the package code names, every local action and
//! script the workflow's steps run (M4 S7: the title's check, lavapipe, Rust's setup), every xtask module
//! `package` reaches from `platforms/` and the command line, and no other xtask module, so a change to
//! the goldens' runner alone builds no packages. Every filter must name something that exists.

use std::fs;
use std::path::Path;

use super::{ICON_FILE, IDENTITY_FILE, ios_store, notices, privacy_manifest, steam, steampipe};
use crate::workspace;

const WORKFLOW: &str = ".github/workflows/packages.yml";

/// Repository files packaging reads, or that build or link the game only for a package: the package
/// code's own constants, the templates and projects it fills, what the shipped notices are made from
/// (deny.toml's licences among them), and what compiles in the build number,
/// Windows' resources and the symbols' checker. The repository's own actions and scripts the workflow
/// runs are found in it ([`run_by_the_workflow`]).
const READ: &[&str] = &[
    ".github/scripts/package_inputs.txt",
    ".github/scripts/flash_lanes.py",
    "tools/sapphire_pipeline/compat/gcc10_avx2.h",
    "crates/sapphire_jolt_sys/cpp/gcc10.h",
    WORKFLOW,
    IDENTITY_FILE,
    super::fused::ALLOWED,
    "xtask/layers.toml",
    ICON_FILE,
    ios_store::ENTITLEMENTS_FILE,
    privacy_manifest::MANIFEST_FILE,
    steam::MACOS_ENTITLEMENTS,
    steam::WINDOWS_MANIFEST,
    steampipe::IDS_FILE,
    notices::CONFIG,
    notices::DENY,
    notices::FSR1,
    notices::RUST_STD,
    "third_party/jolt/LICENSE",
    "platform/ios/Info.plist",
    "platform/macos/Info.plist",
    "platform/android/app/build.gradle.kts",
    ".cargo/config.toml",
    "rust-toolchain.toml",
    "game/game_app/build.rs",
    "game/game_app/Cargo.toml",
    "game/game_app/src/main.rs",
    "tools/os_litter.rs",
    "tools/sapphire_pipeline/src/icon.rs",
    "tools/sapphire_symbols/src/main.rs",
];

#[test]
fn the_packages_workflow_runs_on_what_packaging_reads() {
    let root = workspace::root();
    let text = fs::read_to_string(root.join(WORKFLOW)).unwrap();
    let inputs = fs::read_to_string(root.join(".github/scripts/package_inputs.txt")).unwrap();
    let filters: Vec<_> = inputs.lines().collect();
    assert!(text.contains("pr_gates.py --packages"));
    assert!(!filters.is_empty(), "{WORKFLOW} has no pull_request paths");
    let runs = |path: &str| {
        filters.iter().any(|&filter| {
            filter == path || filter.strip_suffix("**").is_some_and(|dir| path.starts_with(dir))
        })
    };

    for path in READ.iter().copied().chain(super::privacy::STRINGS.map(|(_, path)| path)) {
        assert!(root.join(path).is_file(), "{path} is gone: update this list");
        assert!(runs(path), "{WORKFLOW} doesn't run on {path}, which packaging reads");
    }
    let own = run_by_the_workflow(&root, &text);
    for wanted in [".github/scripts/title_drawn.py", ".github/actions/lavapipe/action.yml"] {
        assert!(own.iter().any(|path| path == wanted), "the workflow's {wanted} wasn't found: {own:?}");
    }
    for path in &own {
        assert!(root.join(path).is_file(), "{WORKFLOW} runs {path}, which isn't there");
        assert!(runs(path), "{WORKFLOW} runs {path}, so its filters should name it");
    }

    let src = root.join("xtask/src");
    let reached = reached_modules(&src);
    for entry in fs::read_dir(&src).unwrap() {
        let path = entry.unwrap().path();
        let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
        if path.extension().is_none_or(|extension| extension != "rs") {
            continue;
        }
        let wanted = name == "main" || reached.iter().any(|module| module == name);
        let file = format!("xtask/src/{name}.rs");
        assert_eq!(
            runs(&file),
            wanted,
            "{file}: packaging {} it, so {WORKFLOW}'s filters should {}",
            if wanted { "reaches" } else { "never reaches" },
            if wanted { "name it" } else { "leave it out" }
        );
    }
    for entry in fs::read_dir(src.join("platforms")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        assert!(runs(&format!("xtask/src/platforms/{name}")), "{WORKFLOW} doesn't run on platforms/{name}");
    }

    for filter in &filters {
        let base = filter.strip_suffix("/**").unwrap_or(filter);
        assert!(!base.contains(['!', '*', '?', '[']), "unsupported package filter: {filter}");
        let exists = match filter.split_once('*') {
            Some((dir, _)) => root.join(dir.trim_end_matches('/')).is_dir(),
            None => root.join(filter).is_file(),
        };
        assert!(exists, "{WORKFLOW} filters on {filter}, which names nothing");
    }
}

#[test]
fn grouped_imports_name_each_module() {
    assert_eq!(
        crate_modules("use crate::{content::{self, Cook}, release};\nuse crate::workspace;"),
        ["content", "release", "workspace"]
    );
    assert_eq!(crate_modules("use crate::{baked, content, release, workspace};").len(), 4);
}

/// The repository's own files `workflow` runs: each local action it uses (`./.github/actions/<name>`, as its
/// `action.yml`), each script it names under `.github/scripts/`, and each script those actions run
/// (`$GITHUB_ACTION_PATH/../../scripts/<name>`). A change to any of them changes what the jobs do.
fn run_by_the_workflow(root: &Path, workflow: &str) -> Vec<String> {
    let name = |text: &str| -> String {
        text.chars().take_while(|&c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')).collect()
    };
    let mut found = Vec::new();
    let mut add = |path: String| {
        if !found.contains(&path) {
            found.push(path);
        }
    };
    for (at, _) in workflow.match_indices("./.github/actions/") {
        let action =
            format!(".github/actions/{}/action.yml", name(&workflow[at + "./.github/actions/".len()..]));
        let text = fs::read_to_string(root.join(&action)).unwrap_or_default();
        for (at, _) in text.match_indices("../../scripts/") {
            add(format!(".github/scripts/{}", name(&text[at + "../../scripts/".len()..])));
        }
        add(action);
    }
    for (at, _) in workflow.match_indices(".github/scripts/") {
        add(format!(".github/scripts/{}", name(&workflow[at + ".github/scripts/".len()..])));
    }
    found.sort();
    found
}

/// The top-level xtask modules `platforms` reaches through `crate::` paths, itself included.
fn reached_modules(src: &Path) -> Vec<String> {
    let mut reached = vec!["platforms".to_owned()];
    let mut next = 0;
    while next < reached.len() {
        let module = reached[next].clone();
        next += 1;
        let mut texts = Vec::new();
        let file = src.join(format!("{module}.rs"));
        if file.is_file() {
            texts.push(fs::read_to_string(file).unwrap());
        }
        if src.join(&module).is_dir() {
            for entry in fs::read_dir(src.join(&module)).unwrap() {
                texts.push(fs::read_to_string(entry.unwrap().path()).unwrap());
            }
        }
        for text in texts {
            for used in crate_modules(&text) {
                let exists = src.join(format!("{used}.rs")).is_file() || src.join(&used).is_dir();
                if exists && !reached.contains(&used) {
                    reached.push(used);
                }
            }
        }
    }
    reached
}

/// The first segment of every `crate::` path in `text`, through `use crate::{a, b::c}` groups too.
fn crate_modules(text: &str) -> Vec<String> {
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = Vec::new();
    for (at, _) in text.match_indices("crate::") {
        let rest = &text[at + "crate::".len()..];
        let Some(group) = rest.strip_prefix('{') else {
            found.push(rest.chars().take_while(|&c| ident(c)).collect());
            continue;
        };
        let (mut depth, mut item_start, mut name) = (1, true, String::new());
        for c in group.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                ',' if depth == 1 => {
                    found.push(std::mem::take(&mut name));
                    item_start = true;
                }
                c if depth == 1 && item_start && ident(c) => name.push(c),
                _ if !name.is_empty() => {
                    found.push(std::mem::take(&mut name));
                    item_start = false;
                }
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
        if !name.is_empty() {
            found.push(name);
        }
    }
    found.retain(|name: &String| !name.is_empty());
    found
}
