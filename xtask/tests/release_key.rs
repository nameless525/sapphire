//! What the programs xtask starts are given of the release key.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

/// Stands in for cargo and for the pipeline that cargo says it built. It keeps the environment it was started
/// with, and prints what cargo prints of a built executable, naming itself.
const STAND_IN: &str = r#"#!/bin/sh
{ echo "started: $*"; env; } >> "$STARTED"
printf '{"reason":"compiler-artifact","target":{"name":"sapphire_pipeline","kind":["bin"]},'
printf '"filenames":[],"executable":"%s"}\n' "$CARGO"
"#;

/// `release-key` signs nothing, so neither the cargo that builds the pipeline nor the pipeline is given the key,
/// though the shell that ran xtask had it set.
#[test]
fn a_program_that_signs_nothing_starts_without_the_release_key() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("release_key");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (stand_in, started) = (dir.join("cargo"), dir.join("started.txt"));
    fs::write(&stand_in, STAND_IN).unwrap();
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).unwrap();

    let ran = Command::new(env!("CARGO_BIN_EXE_xtask"))
        .args(["release-key", "public", "release.key"])
        .env("CARGO", &stand_in)
        .env("STARTED", &started)
        .env("SAPPHIRE_RELEASE_KEY", "the key")
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));

    let started = fs::read_to_string(&started).unwrap();
    assert!(started.contains("started: build "), "cargo ran:\n{started}");
    assert!(started.contains("started: release-key public release.key"), "the pipeline ran:\n{started}");
    let given: Vec<_> = started.lines().filter(|line| line.starts_with("SAPPHIRE_RELEASE_KEY")).collect();
    assert!(given.is_empty(), "{} of the 2 programs were given the key", given.len());
}
