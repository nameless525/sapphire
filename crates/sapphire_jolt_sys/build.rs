//! Builds Jolt Physics and the bridge into one static library, in one build with one set of flags
//! ([`flags`]), on every target.
//!
//! The vendored source stays as upstream wrote it: a copy goes into `OUT_DIR`, and [`patch`] changes the
//! copy. Each patch must be the one `patches.lock` names and must fit line for line, or the build fails.

#[path = "build/flags.rs"]
mod flags;
#[path = "build/patch.rs"]
mod patch;

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use flags::Compiler;

/// The static library's name, as `links` in Cargo.toml has it.
const LIBRARY: &str = "sapphire_jolt";

fn main() {
    if let Err(error) = build() {
        // Cargo shows a failed script's panic in full.
        panic!("Jolt can't be built: {error}");
    }
}

fn build() -> Result<(), String> {
    let manifest = PathBuf::from(var("CARGO_MANIFEST_DIR")?);
    let out = PathBuf::from(var("OUT_DIR")?);
    let vendored = manifest.join("../../third_party/jolt");
    for path in ["Jolt", "patches"].map(|name| vendored.join(name)) {
        println!("cargo::rerun-if-changed={}", path.display());
    }
    for name in ["build.rs", "build", "cpp"] {
        println!("cargo::rerun-if-changed={name}");
    }

    let tree = out.join("jolt");
    if tree.exists() {
        fs::remove_dir_all(&tree).map_err(|error| format!("{}: {error}", tree.display()))?;
    }
    let mut sources = BTreeSet::new();
    copy(&vendored.join("Jolt"), &tree.join("Jolt"), &mut sources)?;
    for path in patch::apply_locked(&vendored.join("patches"), &tree)? {
        if path.ends_with(".cpp") && !sources.contains(&tree.join(&path)) {
            return Err(format!("{path} is patched and not compiled"));
        }
    }

    let arch = var("CARGO_CFG_TARGET_ARCH")?;
    let vendor = var("CARGO_CFG_TARGET_VENDOR")?;
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        // Dev builds too: an unoptimized Jolt is too slow to play, and its digest must be release's.
        .opt_level(3)
        // What the crate is built with is in `flags` and nowhere else. A `-C target-cpu` for Rust would
        // give Jolt FMA or AVX, and other results.
        .inherit_rustflags(false)
        // Whatever the profile's debug level, or it would change the code.
        .force_frame_pointer(true)
        .warnings(true)
        .include(&tree)
        .files(&sources)
        .files(
            [
                "bridge.cpp",
                "field.cpp",
                "figure.cpp",
                "ground.cpp",
                "kicked.cpp",
                "solids.cpp",
                "statics.cpp",
            ]
            .map(|name| manifest.join("cpp").join(name)),
        );
    for &(name, value) in flags::DEFINITIONS {
        build.define(name, value);
    }
    let compiler = Compiler::of(&build.get_compiler());
    for flag in flags::flags(compiler, &arch, &vendor) {
        build.flag(flag);
    }
    for flag in flags::header(compiler, &manifest.join("cpp")) {
        build.flag(flag);
    }

    // Line tables, as the profiles have for Rust. Cargo only says whether there's debug information, which cc
    // takes for all of it: 40 MB of types a build. After cc's own `-gdwarf`, which asks for all of it too.
    if var("DEBUG")? != "false" && !compiler.is_msvc() {
        build.flag("-g1");
    }

    // The whole command line, with what the environment puts before ours (`CXX`) and after (`CXXFLAGS`).
    let tool = build.get_compiler();
    let command = tool.to_command();
    // The compiler is an argument itself behind a wrapper such as sccache.
    let args = command.get_args().filter(|&arg| arg != tool.path());
    let args: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
    flags::check(compiler, &arch, &args)?;

    build.try_compile(LIBRARY).map_err(|error| error.to_string())?;

    // For the tests, which read the library that was linked.
    let archive = if compiler.is_msvc() { format!("{LIBRARY}.lib") } else { format!("lib{LIBRARY}.a") };
    println!("cargo::rustc-env=SAPPHIRE_JOLT_ARCHIVE={}", out.join(archive).display());
    println!("cargo::rustc-env=SAPPHIRE_JOLT_TARGET={}", var("TARGET")?);
    Ok(())
}

/// Copies a folder, and collects the `.cpp` files of the copy.
fn copy(from: &Path, to: &Path, sources: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let failed = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    fs::create_dir_all(to).map_err(|error| failed(to, error))?;
    for entry in fs::read_dir(from).map_err(|error| failed(from, error))? {
        let entry = entry.map_err(|error| failed(from, error))?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        if source.is_dir() {
            copy(&source, &target, sources)?;
            continue;
        }
        // Not `fs::copy`, which would keep a read-only checkout's permissions, and the patches write here.
        let bytes = fs::read(&source).map_err(|error| failed(&source, error))?;
        fs::write(&target, bytes).map_err(|error| failed(&target, error))?;
        if target.extension().is_some_and(|extension| extension == "cpp") {
            sources.insert(target);
        }
    }
    Ok(())
}

fn var(name: &str) -> Result<String, String> {
    env::var(name).map_err(|error| format!("{name}: {error}"))
}
