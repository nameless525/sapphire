//! `cargo xtask golden [--update] [--scene <name> | --shard <index>/<count>]
//! [--scene-timeout <seconds>]`: golden-image tests (spec §9 gate 3).
//!
//! Cooks the desktop content and the benchmark's `ci` district beside it (`bench::with_content`, M5 X4: the
//! district's scenes draw it), builds the sandbox and `sapphire_testkit` for the host, then
//! runs `sapphire_testkit golden`, which owns the scenes, their deadlines, the split into shards
//! and the comparison (`sapphire_testkit::scenes`). It runs as a process because nothing may
//! depend on a tool crate (rule R1), as with `sapphire_pipeline`.
//!
//! Every scene plays in the shipping sandbox but one that says `dev: true` in `tests/golden/scenes.ron`, which
//! needs what only a development build carries (the traversal course, a zone code builds: M6 A16b). When the
//! testkit says the run's scenes hold one (`golden-needs-dev`), the sandbox is built with `--features dev` first,
//! then the shipping one, and handed over as `--dev-sandbox`; each build is this run's own copy, so neither
//! replaces the other, and the shipping build is the one left at its usual path.

use std::process::Command;

use anyhow::{Context as _, bail};

use crate::bench;
use crate::platforms::{self, App, Options, SANDBOX};
use crate::workspace::{self, BuildProfile, CargoBuild};

const TESTKIT: &str = "sapphire_testkit";

/// What `cargo xtask golden` runs.
pub struct Golden<'a> {
    pub update: bool,
    pub scene: Option<&'a str>,
    pub shard: Option<&'a str>,
    /// Seconds a scene may take before the testkit stops it (its default when `None`).
    pub scene_timeout: Option<u64>,
}

impl Golden<'_> {
    /// The testkit's arguments that pick the run's scenes.
    fn selection(&self) -> Vec<&str> {
        let mut args = Vec::new();
        if let Some(scene) = self.scene {
            args.extend(["--scene", scene]);
        }
        if let Some(shard) = self.shard {
            args.extend(["--shard", shard]);
        }
        args
    }
}

pub fn run(golden: &Golden<'_>) -> anyhow::Result<()> {
    let app = App::load(SANDBOX)?;
    let env = platforms::host_build_env()?;
    let testkit = workspace::build_binary(
        &CargoBuild { package: TESTKIT, target: None, profile: BuildProfile::Dev, features: &[], env: &env },
        TESTKIT,
    )?;
    let goldens = workspace::root().join("tests").join("golden");
    let output = Command::new(&testkit)
        .arg("golden-needs-dev")
        .arg("--goldens")
        .arg(&goldens)
        .args(golden.selection())
        .output()
        .with_context(|| format!("failed to run {}", testkit.display()))?;
    let answer = String::from_utf8_lossy(&output.stdout);
    // The development sandbox first and the shipping one last, as CI's golden inputs build them, so what a build
    // leaves at `target/debug/sapphire_sandbox` after this run is the shipping build: the Metal job's diagnostics
    // launch it from there.
    let dev_sandbox = match (output.status.success(), answer.trim()) {
        (true, "dev") => {
            let options = Options { features: vec!["dev".to_owned()], ..Options::default() };
            Some(platforms::host_executable(&app, &options)?)
        }
        (true, "shipping") => None,
        _ => bail!(
            "`{TESTKIT} golden-needs-dev` failed ({}): {}{}",
            output.status,
            answer.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    };
    // Held while the sandbox runs, so no other xtask run recooks the content under it, and the copy of
    // the sandbox every scene launches stays what this built.
    let (content, sandbox) = platforms::desktop_build(&app, &Options::default())?;
    let content = bench::with_content(content)?;
    let mut command = Command::new(testkit);
    command.arg("golden").arg("--sandbox").arg(sandbox.path());
    if let Some(dev) = &dev_sandbox {
        command.arg("--dev-sandbox").arg(dev.path());
    }
    command
        .arg("--content")
        .arg(&content.dir)
        .arg("--goldens")
        .arg(goldens)
        .arg("--out")
        .arg(workspace::output_dir().join("golden"));
    if golden.update {
        command.arg("--update");
    }
    command.args(golden.selection());
    if let Some(seconds) = golden.scene_timeout {
        command.arg("--scene-timeout").arg(seconds.to_string());
    }
    workspace::run(&mut command)
}
