//! What the programs xtask starts are given of the release key and of the upload key's passwords.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

/// Stands in for cargo and for the pipeline that cargo says it built. It keeps the names of our variables it was
/// started with, never a value, since a failure prints them, and prints what cargo prints of a built executable, naming itself.
const STAND_IN: &str = r#"#!/bin/sh
{ echo "started: $*"; env | grep -o '^SAPPHIRE_[A-Z_]*='; } >> "$STARTED"
printf '{"reason":"compiler-artifact","target":{"name":"sapphire_pipeline","kind":["bin"]},'
printf '"filenames":[],"executable":"%s"}\n' "$CARGO"
"#;

/// What only the program that signs may be given.
const SECRETS: [&str; 3] =
    ["SAPPHIRE_RELEASE_KEY", "SAPPHIRE_UPLOAD_KEYSTORE_PASSWORD", "SAPPHIRE_UPLOAD_KEY_PASSWORD"];

/// `release-key` signs nothing, so neither the cargo that builds the pipeline nor the pipeline is given a
/// secret, though the shell that ran xtask had them set.
#[test]
fn a_program_that_signs_nothing_starts_without_a_secret() {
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
        .envs(SECRETS.map(|name| (name, "a secret")))
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}", String::from_utf8_lossy(&ran.stderr));

    let started = fs::read_to_string(&started).unwrap();
    assert!(started.contains("started: build "), "cargo ran:\n{started}");
    assert!(started.contains("started: release-key public release.key"), "the pipeline ran:\n{started}");
    for name in SECRETS {
        let set = format!("{name}=");
        let given = started.lines().filter(|line| *line == set).count();
        assert_eq!(given, 0, "{given} of the 2 programs were given {name}");
    }
}
