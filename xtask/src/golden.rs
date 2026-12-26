//! `cargo xtask golden [--update | --exact] [--scene <name> | --shard <index>/<count>]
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
//! testkit says the run's scenes hold one (`golden-needs`), the sandbox is built with `--features dev` first,
//! then the shipping one, and handed over as `--dev-sandbox`; each build is this run's own copy, so neither
//! replaces the other, and the shipping build is the one left at its usual path.
//!
//! Likewise every scene draws the desktop cook but one that says `cook: mobile`, which draws what a phone ships
//! (M6 C18). Only when the testkit says the run draws one are the mobile content and its `ci` district cooked, as
//! `cargo xtask counts` cooks them, and handed over as `--mobile-content` with how long that took. The testkit
//! never says so on a backend that can't sample the mobile cook's textures, or for any shard but the last.

use std::process::Command;

use anyhow::{Context as _, bail};

use sapphire_time::Stopwatch;

use crate::bench;
use crate::content::{self, Cook};
use crate::platforms::{self, App, Options, SANDBOX};
use crate::workspace::{self, BuildProfile, CargoBuild};

const TESTKIT: &str = "sapphire_testkit";

/// What `cargo xtask golden` runs.
pub struct Golden<'a> {
    pub update: bool,
    pub exact: bool,
    pub scene: Option<&'a str>,
    pub shard: Option<&'a str>,
    /// Seconds a scene may take before the testkit stops it (its default when `None`).
    pub scene_timeout: Option<u64>,
}

/// What the testkit says a run's scenes need past the shipping sandbox and the desktop cook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Needs {
    pub dev_sandbox: bool,
    pub mobile_content: bool,
}

impl Needs {
    /// From `golden-needs` or `counts-needs` output, a need a line, or `None` if it says something else.
    pub fn parse(answer: &str) -> Option<Self> {
        let mut needs = Self::default();
        for line in answer.lines() {
            match line.trim() {
                "dev-sandbox" => needs.dev_sandbox = true,
                "mobile-content" => needs.mobile_content = true,
                _ => return None,
            }
        }
        Some(needs)
    }
}

impl Golden<'_> {
    /// The testkit's arguments that pick the run's scenes.
    fn selection(&self) -> Vec<&str> {
        let mut args = Vec::new();
        if self.exact {
            args.push("--exact");
        }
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
    if golden.exact && golden.update {
        bail!("--exact and --update can't be combined");
    }
    let app = App::load(SANDBOX)?;
    let env = platforms::host_build_env()?;
    let testkit = workspace::build_binary(
        &CargoBuild { package: TESTKIT, target: None, profile: BuildProfile::Dev, features: &[], env: &env },
        TESTKIT,
    )?;
    let goldens = workspace::root().join("tests").join("golden");
    let output = Command::new(&testkit)
        .arg("golden-needs")
        .arg("--goldens")
        .arg(&goldens)
        .args(golden.selection())
        .output()
        .with_context(|| format!("failed to run {}", testkit.display()))?;
    let answer = String::from_utf8_lossy(&output.stdout);
    let needs = match Needs::parse(&answer) {
        Some(needs) if output.status.success() => needs,
        _ => bail!(
            "`{TESTKIT} golden-needs` failed ({}): {}{}",
            output.status,
            answer.trim(),
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    };
    // The development sandbox first and the shipping one last, as CI's golden inputs build them, so what a build
    // leaves at `target/debug/sapphire_sandbox` after this run is the shipping build: the Metal job's diagnostics
    // launch it from there.
    let dev_sandbox = if needs.dev_sandbox {
        let options = Options { features: vec!["dev".to_owned()], ..Options::default() };
        Some(platforms::host_executable(&app, &options)?)
    } else {
        None
    };
    // Held while the sandbox runs, so no other xtask run recooks the content under it, and the copy of
    // the sandbox every scene launches stays what this built.
    let (content, sandbox) = platforms::desktop_build(&app, &Options::default())?;
    let content = bench::with_content(content)?;
    let mobile = if needs.mobile_content {
        let clock = Stopwatch::start();
        let mobile = bench::with_content(content::cook(Cook::Mobile)?)?;
        Some((mobile, clock.elapsed()))
    } else {
        None
    };
    let mut command = Command::new(testkit);
    command.arg("golden").arg("--sandbox").arg(sandbox.path());
    if let Some(dev) = &dev_sandbox {
        command.arg("--dev-sandbox").arg(dev.path());
    }
    command.arg("--content").arg(&content.dir);
    if let Some((mobile, cook)) = &mobile {
        command.arg("--mobile-content").arg(&mobile.dir);
        command.arg("--mobile-cook-seconds").arg(cook.as_secs_f64().ceil().to_string());
    }
    command.arg("--goldens").arg(goldens).arg("--out").arg(workspace::output_dir().join("golden"));
    if golden.update {
        command.arg("--update");
    }
    command.args(golden.selection());
    if let Some(seconds) = golden.scene_timeout {
        command.arg("--scene-timeout").arg(seconds.to_string());
    }
    workspace::run(&mut command)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_testkit_s_needs_are_read_whole_or_refused() {
        assert_eq!(Needs::parse(""), Some(Needs::default()), "a run of shipping scenes on the desktop cook");
        assert_eq!(Needs::parse("dev-sandbox\n"), Some(Needs { dev_sandbox: true, ..Needs::default() }));
        assert_eq!(
            Needs::parse("dev-sandbox\nmobile-content\n"),
            Some(Needs { dev_sandbox: true, mobile_content: true })
        );
        // A need this doesn't know must stop the run: its scenes would be refused after the build and the cook.
        assert_eq!(Needs::parse("mobile-content\neditor-content\n"), None);
    }
}
