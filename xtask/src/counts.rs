//! `cargo xtask counts [--update] [--differences <file>] [--walk <name>]... [--walk-timeout <seconds>]`: CI's scale
//! lane (M5 X4).
//!
//! Cooks the desktop content and the benchmark's `ci` district beside it ([`bench::with_content`]), and the
//! mobile content and district the same way for the phone tiers' walks (M5 Z3), builds
//! the sandbox, its dev build (for the fight with effects at their caps, M6 Z3) and `sapphire_testkit` as the golden
//! scenes do, then runs `sapphire_testkit counts`, which
//! walks the district's tour at each tier's settings and holds what each walk counted to
//! `tests/counts/district-ci.txt` (`sapphire_testkit::counts`), or with `--differences` to the table plus a GPU
//! family's differences from it (lavapipe's: `tests/counts/district-ci-vulkan-lavapipe.txt`,
//! `sapphire_testkit::counts::differences`). It runs as a process because nothing may depend on a
//! tool crate (rule R1).

use std::process::Command;

use crate::bench::{self, Preset};
use crate::content::{self, Cook};
use crate::platforms::{self, App, Options, SANDBOX};
use crate::workspace::{self, BuildProfile, CargoBuild};

const TESTKIT: &str = "sapphire_testkit";

/// The committed table, relative to the workspace root.
pub const TABLE: &str = "tests/counts/district-ci.txt";

/// What `cargo xtask counts` runs.
pub struct Counts<'a> {
    pub update: bool,
    /// A GPU family's differences from the table, which the walks are held to beside it.
    pub differences: Option<&'a std::path::Path>,
    pub walks: &'a [String],
    /// Seconds a walk may take before the testkit stops it (its default when `None`).
    pub walk_timeout: Option<u64>,
}

pub fn run(counts: &Counts<'_>) -> anyhow::Result<()> {
    let env = platforms::host_build_env()?;
    let testkit = workspace::build_binary(
        &CargoBuild { package: TESTKIT, target: None, profile: BuildProfile::Dev, features: &[], env: &env },
        TESTKIT,
    )?;
    let answer = workspace::output(Command::new(&testkit).arg("counts-needs").args(counts.walks))?;
    let needs = crate::golden::Needs::parse(&answer)
        .ok_or_else(|| anyhow::anyhow!("unexpected counts-needs output {answer:?}"))?;
    let app = App::load(SANDBOX)?;
    let dev = Options { features: vec!["dev".to_owned()], ..Options::default() };
    let dev_sandbox = if needs.dev_sandbox { Some(platforms::host_executable(&app, &dev)?) } else { None };
    let (content, sandbox) = platforms::desktop_build(&app, &Options::default())?;
    let content = bench::with_content(content)?;
    // Updating the table refreshes both source digests, even for a limited walk selection.
    let mobile = if needs.mobile_content || counts.update {
        Some(bench::with_content(content::cook(Cook::Mobile)?)?)
    } else {
        None
    };
    let mut command = Command::new(testkit);
    command
        .arg("counts")
        .arg("--sandbox")
        .arg(sandbox.path())
        .arg("--repository")
        .arg(workspace::root())
        .arg("--content")
        .arg(&content.dir)
        .arg("--sources")
        .arg(bench::source_dir(Preset::Ci))
        .arg("--table")
        .arg(workspace::root().join(TABLE))
        .arg("--out")
        .arg(workspace::output_dir().join("counts"));
    if let Some(mobile) = &mobile {
        command
            .arg("--mobile-content")
            .arg(&mobile.dir)
            .arg("--mobile-sources")
            .arg(bench::source_dir_for(Preset::Ci, Cook::Mobile));
    }
    if let Some(dev_sandbox) = &dev_sandbox {
        command.arg("--dev-sandbox").arg(dev_sandbox.path());
    }
    if counts.update {
        command.arg("--update");
    }
    if let Some(differences) = counts.differences {
        command.arg("--differences").arg(differences);
    }
    for walk in counts.walks {
        command.args(["--walk", walk]);
    }
    if let Some(seconds) = counts.walk_timeout {
        command.arg("--walk-timeout").arg(seconds.to_string());
    }
    workspace::run(&mut command)
}
