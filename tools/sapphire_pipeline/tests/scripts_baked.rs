//! What a build runs of Luau (`content/baked/`): the prelude, every script and every dialogue's
//! conditions, each held to its source by compiling it again here, on every platform CI has. A shipping game
//! links no compiler, so these are the only bytes it has, and a replay's tables hash takes the scripts'.
//!
//! `SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked` makes them all again.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use sapphire_bytecode::compile::{LUAU_VERSION, SHIPPING_LEVEL, compile_unchecked};
use sapphire_bytecode::{SCAN_VERSION, cook};
use sapphire_dialogue::{DialogueDocument, FlagRegistry};

/// Under `content/`, so a boss and its script still arrive by commits that touch nothing else.
const BAKED: &str = "content/baked";

const PRELUDE: &str = "crates/sapphire_script/src/prelude.luau";

/// Where scripts and dialogues are: the game's, and the ones the scenarios made by code bind.
const SOURCES: [&str; 2] = ["content", "crates/sapphire_script/test_content"];

/// Scripts no build binds, which their own tests compile.
const TESTS_ONLY: [&str; 1] = ["crates/sapphire_script/test_content/party-field.luau"];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// Every file under `directory` whose name ends with `ending`, from the repository's root, sorted.
fn files(directory: &str, ending: &str, found: &mut Vec<String>) {
    for entry in fs::read_dir(root().join(directory)).unwrap_or_else(|error| panic!("{directory}: {error}")) {
        let entry = entry.expect("a directory entry");
        let path = format!("{directory}/{}", entry.file_name().to_string_lossy());
        if entry.file_type().expect("its type").is_dir() {
            files(&path, ending, found);
        } else if path.ends_with(ending) {
            found.push(path);
        }
    }
    found.sort();
}

fn sources(ending: &str) -> Vec<String> {
    let mut found = Vec::new();
    for directory in SOURCES {
        files(directory, ending, &mut found);
    }
    // The editor's own scripts run in the editor's VM.
    found.retain(|path| !path.ends_with(".edit.luau") && !TESTS_ONLY.contains(&path.as_str()));
    found
}

fn digest(bytes: impl AsRef<[u8]>) -> String {
    blake3::hash(bytes.as_ref()).to_hex().to_string()
}

/// `path`'s file name without `ending`: what its baked file is called.
fn stem<'a>(path: &'a str, ending: &str) -> &'a str {
    let file = path.rsplit('/').next().expect("a file");
    file.strip_suffix(ending).unwrap_or_else(|| panic!("{path} isn't a {ending}"))
}

/// The files `baked/` holds, by name, as this build's compiler makes them.
fn bake() -> BTreeMap<String, Vec<u8>> {
    let mut baked = BTreeMap::new();
    let mut keep = |name: String, bytes: Vec<u8>| {
        assert!(baked.insert(name.clone(), bytes).is_none(), "two sources bake to {name}: rename one");
    };
    let mut index = String::from(
        "// Made by `SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked`. Don't edit.\n\
         // `crates/sapphire_script/src/baked.rs` includes it.\n\
         \n",
    );
    writeln!(index, "pub(super) const LUAU: &str = {LUAU_VERSION:?};").expect("a string");
    writeln!(index, "pub(super) const SCAN: u32 = {SCAN_VERSION};").expect("a string");
    // Each chunk's digest is a comment, for `xtask` to hold the file to: a build has no use for it.
    let row = |path: &str, text: &str, file: &str, chunk: &[u8]| {
        format!(
            "Baked {{\n    path: {path:?},\n    #[cfg(feature = \"compile\")]\n    source: {:?},\n    chunk: \
             include_bytes!({file:?}), // blake3 {}\n    #[cfg(feature = \"compile\")]\n    text: \
             include_str!(\"../../{path}\"),\n}}",
            digest(text),
            digest(chunk)
        )
    };

    let text = read(PRELUDE);
    let chunk = compile_unchecked(&text, SHIPPING_LEVEL).unwrap_or_else(|error| panic!("{PRELUDE}: {error}"));
    writeln!(index, "\npub(super) const PRELUDE: Baked = {};", row(PRELUDE, &text, "prelude.luauc", &chunk))
        .expect("a string");
    keep("prelude.luauc".to_owned(), chunk);

    index.push_str("\npub(super) const SCRIPTS: &[Baked] = &[\n");
    for path in sources(".luau") {
        let text = read(&path);
        let chunk = cook(&text).unwrap_or_else(|error| panic!("{path}: {error}"));
        let file = format!("{}.luauc", stem(&path, ".luau"));
        let chunk = chunk.into_bytes();
        writeln!(index, "{},", row(&path, &text, &file, &chunk)).expect("a string");
        keep(file, chunk);
    }

    index.push_str("];\n\npub(super) const CONDITIONS: &[BakedConditions] = &[\n");
    let registry = FlagRegistry::from_ron(&read("content/flags.ron")).expect("the flags read");
    for path in sources(".dialogue.ron") {
        let document =
            DialogueDocument::from_ron(&read(&path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        let source = document.conditions_source(&registry).unwrap_or_else(|error| panic!("{path}: {error}"));
        let Some(source) = source else { continue };
        let chunk = cook(&source).unwrap_or_else(|error| panic!("{path}: {error}"));
        let chunk = chunk.into_bytes();
        let file = format!("{}.conditions.luauc", stem(&path, ".dialogue.ron"));
        writeln!(
            index,
            "// {path}\nBakedConditions {{\n    source: {:?},\n    chunk: include_bytes!({file:?}), // blake3 {}\n}},",
            digest(&source),
            digest(&chunk),
        )
        .expect("a string");
        keep(file, chunk);
    }
    index.push_str("];\n");
    keep("index.inc".to_owned(), index.into_bytes());
    baked
}

/// The chunk `mlua` compiles for itself as it makes a VM, which its bindings hold compiled for a build with no
/// compiler (third_party/mlua-sys/SOURCE.md), by the options `mlua` gives it.
#[test]
fn mluas_own_chunk_is_what_its_source_compiles_to() {
    const SOURCE: &str = "third_party/mlua-sys/src/luau/mlua_require.luau";
    let made = mlua::chunk::Compiler::new().compile(read(SOURCE)).expect("it compiles");
    let compiled = root().join(SOURCE).with_extension("luauc");
    if std::env::var_os("SAPPHIRE_BAKE_SCRIPTS").is_some() {
        fs::write(&compiled, &made).expect("writes");
    }
    assert!(
        fs::read(&compiled).expect("it's committed") == made,
        "{SOURCE}'s bytecode isn't what it compiles to: SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline \
         --test scripts_baked"
    );
}

#[test]
fn what_a_build_runs_is_what_its_sources_compile_to() {
    let baked = bake();
    let directory = root().join(BAKED);
    let held = || -> BTreeMap<String, Vec<u8>> {
        let entries = fs::read_dir(&directory).expect("the baked scripts");
        entries
            .map(|entry| {
                let path = entry.expect("a directory entry").path();
                let name = path.file_name().expect("a file").to_string_lossy().into_owned();
                (name, fs::read(&path).expect("reads"))
            })
            .collect()
    };
    if std::env::var_os("SAPPHIRE_BAKE_SCRIPTS").is_some() {
        for stale in held().keys().filter(|name| !baked.contains_key(*name)) {
            fs::remove_file(directory.join(stale)).expect("removes a copy whose source is gone");
        }
        for (name, bytes) in &baked {
            fs::write(directory.join(name), bytes).expect("writes");
        }
    }
    let held = held();
    let again = "SAPPHIRE_BAKE_SCRIPTS=1 cargo test -p sapphire_pipeline --test scripts_baked, then cargo xtask \
                 replay --update if a script changed";
    for name in baked.keys() {
        assert!(held.contains_key(name), "{BAKED}/{name} isn't there, and a source needs it: {again}");
    }
    for (name, bytes) in &held {
        let made = baked.get(name).unwrap_or_else(|| panic!("{BAKED}/{name} has no source: {again}"));
        assert!(made == bytes, "{BAKED}/{name} isn't what its source compiles to: {again}");
    }
}
