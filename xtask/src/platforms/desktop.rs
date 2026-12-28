//! The host desktop (Windows, Linux or macOS): run the build in place against the cooked
//! content, or bundle it as a portable directory, the layout installers and Steam depots
//! start from (spec §2).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::Context as _;

use super::notices::{self, Notices};
use super::{App, Bundle, BundleClaim, HostExecutable, Options, Platform, macos};
use crate::content::{self, Cook};
use crate::workspace;

use super::CONTENT_DIR_ENV;

/// Builds `target/desktop/<Name>/` ([`assemble`]).
pub fn bundle(app: &App, options: &Options) -> anyhow::Result<Bundle> {
    let claim = BundleClaim::take(Platform::Desktop)?;
    let executable = HostExecutable::for_app(app, options)?;
    let notices = notices::for_build(app, None, &options.features)?;
    let dir = claim.staging(&app.bundle_name)?;
    workspace::remove_dir_if_exists(&dir)?;
    let content = content::cook(Cook::Desktop)?;
    assemble(&dir, executable.path(), &content.dir, &notices)?;
    drop(content);
    claim.publish(&dir)
}

/// Lays a desktop's bundle out in `dir`, as players and Steam's depots get it: the executable, the cook in
/// `content/` beside it, where the platform layer looks by default, and the notices of what it links beside
/// both. Returns where the executable went.
pub fn assemble(dir: &Path, executable: &Path, content: &Path, notices: &Notices) -> anyhow::Result<PathBuf> {
    fs::create_dir_all(dir).with_context(|| format!("failed to create {}", dir.display()))?;
    let name = executable.file_name().context("the executable path has no file name")?;
    let shipped = dir.join(name);
    fs::copy(executable, &shipped)
        .with_context(|| format!("failed to copy {} into the bundle", executable.display()))?;
    workspace::copy_dir(content, &dir.join("content"))?;
    notices.write_into(dir)?;
    Ok(shipped)
}

/// Cooks for desktop, builds for the host and runs the executable in the foreground
/// against the cooked directory, without bundling.
pub fn run(app: &App, options: &Options, args: &[String]) -> anyhow::Result<()> {
    let (content, executable) = prepare(app, options)?;
    // A dry run's copy is gone by the time anyone reads the line.
    let mut command = Command::new(if options.dry_run { executable.built() } else { executable.path() });
    command.args(args).env(CONTENT_DIR_ENV, &content.dir);
    // Held while the app runs, so no other xtask run recooks the content under it, unless the
    // build hot reloads: it remounts the packs `cargo xtask content` rewrites while it runs
    // (written under temporary names and renamed into place), so a recook must not wait for it.
    let _held = (!super::takes_recooks(options)).then_some(content);
    super::launch(&mut command, options)
}

/// Cooks for desktop and builds for the host: what [`run`] launches.
pub fn prepare(app: &App, options: &Options) -> anyhow::Result<(content::Cooked, HostExecutable)> {
    let executable = HostExecutable::for_app(app, options)?;
    let content = content::cook(Cook::Desktop)?;
    Ok((content, executable))
}

/// Host-specific build environment: only macOS needs any (see [`macos::build_env`]).
pub fn build_env() -> anyhow::Result<Vec<(&'static str, OsString)>> {
    if std::env::consts::OS == "macos" { macos::build_env() } else { Ok(Vec::new()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A desktop's bundle has the crates' notices beside the executable and the cook, whose own notices (the
    /// fonts') stay in `content/` as the cook wrote them (M6 X6).
    #[test]
    fn the_notices_lie_beside_the_executable() {
        let scratch = std::env::temp_dir().join(format!("xtask-desktop-bundle-{}", std::process::id()));
        workspace::remove_dir_if_exists(&scratch).unwrap();
        let cooked = scratch.join("cooked");
        fs::create_dir_all(&cooked).unwrap();
        fs::write(cooked.join("shared.spack"), "pack").unwrap();
        fs::write(cooked.join(notices::FILE), "the fonts' licences").unwrap();
        let executable = scratch.join("game_app");
        fs::write(&executable, "binary").unwrap();
        let notices = Notices { text: "the crates' licences".into(), crates: 0, groups: 0 };

        let dir = scratch.join("SapphireGame");
        let shipped = assemble(&dir, &executable, &cooked, &notices).unwrap();
        assert_eq!(shipped, dir.join("game_app"));
        assert_eq!(fs::read_to_string(dir.join("NOTICES.txt")).unwrap(), "the crates' licences");
        assert_eq!(fs::read_to_string(dir.join("content/NOTICES.txt")).unwrap(), "the fonts' licences");
        assert_eq!(fs::read_to_string(dir.join("content/shared.spack")).unwrap(), "pack");
        workspace::remove_dir_if_exists(&scratch).unwrap();
    }
}
