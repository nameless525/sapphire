//! The five patches that change a result do what they say. The C ABI reaches none of the code they touch, so the
//! probe, `patches.cpp`, asks Jolt itself: it's compiled here with the library's own compiler and flags, and
//! linked with the library that was built.
//!
//! The control is the same probe with upstream's own files in place of the patched ones. It must break every
//! promise, or the probe couldn't tell.

#[path = "../build/flags.rs"]
#[allow(dead_code, reason = "the build script uses the rest")]
mod flags;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use flags::Compiler;

/// The files the five patches change.
const PATCHED: [&str; 6] = [
    "Jolt/Physics/Body/BodyManager.cpp",
    "Jolt/Physics/Character/CharacterVirtual.cpp",
    "Jolt/Physics/Collision/NarrowPhaseQuery.cpp",
    "Jolt/Physics/Constraints/ContactConstraintManager.cpp",
    "Jolt/Physics/PhysicsSystem.cpp",
    "Jolt/Physics/Vehicle/VehicleCollisionTester.cpp",
];

/// What the probe asks: for `query-bounds`, that one state gives one answer after two histories of the tree, and
/// for the ties, that the lower of two bodies hit at once wins in either order. For `contact-forget`, that a body
/// told of starts afresh and no other does, that a listener hears its contacts go on, and that telling takes no
/// memory.
const PROMISES: [&str; 15] = [
    "ccd-tie",
    "character-tie",
    "contact-forget/impulses",
    "contact-forget/room",
    "query-bounds/cast",
    "query-bounds/closest-ray",
    "query-bounds/closest-ray-limit",
    "query-bounds/collect",
    "query-bounds/collector-ray",
    "query-bounds/collector-ray-limit",
    "query-bounds/overlap",
    "query-bounds/point",
    "wheel-tie/cylinder",
    "wheel-tie/ray",
    "wheel-tie/sphere",
];

/// Builds the probe and runs it: how often each promise didn't hold. The linker takes `instead`'s files over the
/// library's own.
fn broken(name: &str, instead: &[&str]) -> BTreeMap<String, u32> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let archive = Path::new(env!("SAPPHIRE_JOLT_ARCHIVE"));
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("jolt_{name}_{}", std::process::id()));
    fs::create_dir_all(&out).unwrap();

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .opt_level(3)
        .debug(false)
        .target(env!("SAPPHIRE_JOLT_TARGET"))
        .host(env!("SAPPHIRE_JOLT_TARGET"))
        .cargo_metadata(false)
        .inherit_rustflags(false)
        .static_crt(cfg!(target_feature = "crt-static"))
        // The patched copy, so the headers are those the library was compiled with.
        .include(archive.with_file_name("jolt"))
        .out_dir(&out);
    for &(name, value) in flags::DEFINITIONS {
        build.define(name, value);
    }
    let compiler = Compiler::of(&build.get_compiler());
    let vendor = if cfg!(target_vendor = "apple") { "apple" } else { "unknown" };
    for flag in flags::flags(compiler, std::env::consts::ARCH, vendor) {
        build.flag(flag);
    }
    for flag in flags::header(compiler, &manifest.join("cpp")) {
        build.flag(flag);
    }

    let probe = out.join(format!("probe{}", std::env::consts::EXE_SUFFIX));
    let mut link = build.get_compiler().to_command();
    link.current_dir(&out).arg(manifest.join("tests/patches.cpp"));
    link.args(instead.iter().map(|file| manifest.join("../../third_party/jolt").join(file)));
    link.arg(archive);
    if compiler.is_msvc() {
        link.arg(format!("/Fe:{}", probe.display()));
    } else {
        link.arg("-o").arg(&probe);
    }
    run(&mut link);
    let printed = run(&mut Command::new(&probe));
    // Windows can hold on to a program that has just ended, and a folder left behind harms nothing.
    let _ = fs::remove_dir_all(&out);

    printed
        .lines()
        .map(|line| {
            let [name, broken, asked] = line.split(' ').collect::<Vec<_>>().try_into().unwrap();
            assert!(asked.parse::<u32>().unwrap() > 0, "{name} was never asked");
            (name.to_owned(), broken.parse().unwrap())
        })
        .collect()
}

fn run(command: &mut Command) -> String {
    let output = command.output().unwrap_or_else(|error| panic!("{command:?}: {error}"));
    let printed = String::from_utf8_lossy(&output.stdout).into_owned();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{command:?}: {}\n{printed}{errors}", output.status);
    printed
}

#[test]
fn the_patched_library_keeps_every_promise() {
    let expected: BTreeMap<String, u32> = PROMISES.map(|name| (name.to_owned(), 0)).into();
    assert_eq!(broken("patched", &[]), expected);
}

#[test]
fn upstreams_own_files_break_every_promise() {
    let broken = broken("upstream", &PATCHED);
    assert!(broken.keys().eq(PROMISES.iter()), "{broken:?}");
    assert!(broken.values().all(|&count| count > 0), "one the probe can't tell: {broken:?}");
}
