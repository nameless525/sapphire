//! `cargo xtask content`: makes sure the sample sources exist, then cooks and packs `content/`
//! with the pipeline binary (spec §5.27, §7.4).
//!
//! Each cook writes loose cooked files to `target/content/loose/<cook>/` and packs them into
//! `target/content/<cook>/`, which then holds packs (`shared.spack`, a `zone_<stem>.spack` per zone, and
//! `audio.spack`, a `vo_<locale>.spack` per voiced language and `fonts.spack`, which only apps that play
//! sound or show text mount), `NOTICES.txt`,
//! the fonts' licenses, the game's `documents/`, and `release.smanifest`, the unsigned release manifest that
//! names all of it: what apps ship and desktop runs read (M1 A4, M3 U3, M4 P1). A build without `dev` mounts
//! only packs that manifest names, and `cargo xtask release` signs it (`crate::release`).
//!
//! Every run runs the pipeline, whose content cache (`target/content/cache/`, shared by both
//! cooks) makes it incremental: an asset is cooked only when an input its cache key covers
//! changed (its source bytes, sidecar settings, importer and cooker versions, the cook or
//! a file it references), an asset is compressed for a pack only when its cook changed, an
//! output or pack is written only when its bytes change, and cooked files whose source is gone
//! are removed. Rebuilding the pipeline recooks nothing, so a change to an importer, cooker or
//! the packer must bump that stage's version (see `sapphire_pipeline::cache`).
//!
//! With `--watch` it then cooks again each time a source changes, until interrupted ([`watch`], M6 C4): a
//! running dev app's hot reload remounts what that rewrites, and `cargo xtask link watch` pushes it to a device.
//!
//! With `--locked` (CI), a source without a committed `.meta` sidecar fails the cook instead
//! of getting a fresh ID that would be thrown away. A lock file per cook keeps concurrent
//! xtask runs from changing content another run is still copying or running against.
//!
//! Generating missing sources comes first, under a lock of its own
//! (`target/content/generate.lock`), taken and released before the cook's: concurrent runs (a
//! desktop and a mobile cook in one checkout) never generate at once, and none cooks while
//! another is generating. The generators write only missing files, so generation never
//! overwrites a hand edit. With `--locked`, nothing is generated: a missing generated source
//! fails the run, naming it, since generated sources are committed and `--locked` never writes
//! sources.

use std::fmt;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::str::FromStr;

use anyhow::anyhow;

use crate::workspace::{self, BuildProfile, CargoBuild};

pub mod watch;

/// Source assets live here, relative to the workspace root.
pub const SOURCE_DIR: &str = "content";

/// A target cook (spec §2): `desktop` for macOS, Windows and Linux, `mobile` for iOS and
/// Android. Mirrors `sapphire_pipeline::cook::Cook`; xtask runs the pipeline as a
/// process rather than linking it, since nothing may depend on a tool crate.
///
/// `editor` is the desktop cook and what only an editor reads (each zone's shapes, M3 E5), in a folder of its
/// own, so no pack an app ships holds editor data: what `cargo xtask editor` opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cook {
    Desktop,
    Mobile,
    Editor,
}

impl Cook {
    pub fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
            Self::Editor => "editor",
        }
    }

    /// The pipeline's cook it is.
    fn target(self) -> &'static str {
        match self {
            Self::Desktop | Self::Editor => "desktop",
            Self::Mobile => "mobile",
        }
    }
}

impl fmt::Display for Cook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for Cook {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> anyhow::Result<Self> {
        [Self::Desktop, Self::Mobile, Self::Editor]
            .into_iter()
            .find(|cook| cook.name() == s)
            .ok_or_else(|| anyhow!("unknown cook `{s}`; expected `desktop`, `mobile` or `editor`"))
    }
}

/// Where a cook's packs go: `target/content/<cook>/`, the content root apps ship.
pub fn cooked_dir(cook: Cook) -> PathBuf {
    workspace::output_dir().join("content").join(cook.name())
}

/// Where a cook's loose cooked files go: `target/content/loose/<cook>/`, which tools read and
/// which never ships.
fn loose_dir(cook: Cook) -> PathBuf {
    workspace::output_dir().join("content").join("loose").join(cook.name())
}

/// The content cache both cooks share: `target/content/cache/`. Keys include the cook.
fn cache_dir() -> PathBuf {
    workspace::output_dir().join("content").join("cache")
}

/// A cooked content directory, held under a shared lock: no other xtask run recooks it
/// until this is dropped.
#[derive(Debug)]
pub struct Cooked {
    pub dir: PathBuf,
    lock: File,
}

impl Cooked {
    /// Pin a complete cook in the package's private staging area. Consume the guard so
    /// another cook can proceed as soon as the last file is copied, including on error.
    pub fn snapshot(self, out: &Path) -> anyhow::Result<()> {
        let copied = workspace::remove_dir_if_exists(out).and_then(|()| workspace::copy_dir(&self.dir, out));
        // A concurrent child launch can briefly hold another descriptor for the same file.
        // Release the lock explicitly before a writer tries to take it.
        copied.and(self.lock.unlock().map_err(Into::into))
    }
}

/// Generates whatever sources are missing, then cooks all of `content/` for `cook`. Keep the
/// result alive while copying from or running against its directory.
pub fn cook(cook: Cook) -> anyhow::Result<Cooked> {
    cook_reporting(cook, CookFlags::default())
}

/// What `cargo xtask content` passes on to the pipeline's cook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CookFlags<'a> {
    /// Print how long each phase of the cook took and the slowest stages and assets (M6 C12).
    pub report: bool,
    /// Prune the content cache to this size after the cook, as the pipeline's `--cache-max` reads it (M6 C11).
    pub cache_max: Option<&'a str>,
}

/// [`cook`], passing `flags` on: `cargo xtask content --report --cache-max <size>`.
pub fn cook_reporting(cook: Cook, flags: CookFlags<'_>) -> anyhow::Result<Cooked> {
    let pipeline = pipeline()?;

    let source = workspace::root().join(SOURCE_DIR);
    generate(&pipeline)?;

    let (out, lock) = cook_alone(&pipeline, &source, cook, flags)?;
    // Another run may recook in the gap before the shared lock; its output is the same.
    lock.unlock()?;
    workspace::wait_for_lock(
        &lock,
        File::try_lock_shared,
        File::lock_shared,
        &format!("to finish with the {cook} content"),
    )?;
    Ok(Cooked { dir: out, lock })
}

/// Cooks `source` for `cook` into its folders under the cook's lock, held alone: returns the packs' folder and
/// the lock, still held.
fn cook_alone(
    pipeline: &Path,
    source: &Path,
    cook: Cook,
    flags: CookFlags<'_>,
) -> anyhow::Result<(PathBuf, File)> {
    let out = cooked_dir(cook);
    let lock = workspace::lock_file(&out.with_extension("lock"))?;
    workspace::wait_for_lock(
        &lock,
        File::try_lock,
        File::lock,
        &format!("to finish with the {cook} content"),
    )?;
    run_cook(pipeline, source, &loose_dir(cook), &out, cook, true, flags)?;
    Ok((out, lock))
}

/// Generates whatever sources of `content/` are missing, with `pipeline`: each generator says what it writes,
/// so what's missing is the pipeline's to find. It holds its lock only while it does: this and a cook's are
/// never nested. [`cook`] runs it first, and so must whatever copies `content/` to cook ([`cook_copy`]).
pub fn generate(pipeline: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(workspace::output_dir().join("content"))?;
    let mut generate = Command::new(pipeline);
    generate
        .arg("generate")
        .arg("--source")
        .arg(workspace::root().join(SOURCE_DIR))
        .arg("--lock")
        .arg(generate_lock());
    if workspace::locked() {
        generate.arg("--locked");
    }
    workspace::run(&mut generate)
}

/// Cooks `source`, a copy of `content/` with its generated sources, for `cook` into `loose` and `packs`, through
/// the shared cache: what `cargo xtask patch rehearse` cooks its edited release from (M4 P4). `lock_held` is
/// [`CookRun::lock_held`].
pub fn cook_copy(
    source: &Path,
    loose: &Path,
    packs: &Path,
    cook: Cook,
    lock_held: bool,
) -> anyhow::Result<()> {
    run_cook(&pipeline()?, source, loose, packs, cook, lock_held, CookFlags::default())
}

/// Runs the pipeline's cook of `source` into `loose` and `packs`, as `flags` say.
fn run_cook(
    pipeline: &Path,
    source: &Path,
    loose: &Path,
    packs: &Path,
    cook: Cook,
    lock_held: bool,
    flags: CookFlags<'_>,
) -> anyhow::Result<()> {
    let code = workspace::root();
    let run = CookRun {
        source,
        loose,
        packs,
        cook,
        cache: &cache_dir(),
        code: Some(&code),
        locked: workspace::locked(),
        lock_held,
        report: flags.report,
        cache_max: flags.cache_max,
    };
    run_pipeline_cook(pipeline, &run)
}

/// A pipeline cook of a source tree: where it reads and writes, and how.
pub struct CookRun<'a> {
    pub source: &'a Path,
    pub loose: &'a Path,
    pub packs: &'a Path,
    pub cook: Cook,
    pub cache: &'a Path,
    /// The Rust code whose named assets must stay in the shared packs, if any names them.
    pub code: Option<&'a Path>,
    /// Fail on a source without a sidecar.
    pub locked: bool,
    /// The caller holds the packs' lock (`<packs>.lock`) for longer than the cook, so the cook must not wait for
    /// it: without this the pipeline takes it for itself.
    pub lock_held: bool,
    /// Print how long the cook's phases, stages and slowest assets took.
    pub report: bool,
    /// Prune the cache to this size after the cook (`--cache-max`, M6 C11).
    pub cache_max: Option<&'a str>,
}

/// Runs the pipeline's `cook` as `run` says.
pub fn run_pipeline_cook(pipeline: &Path, run: &CookRun<'_>) -> anyhow::Result<()> {
    let mut command = Command::new(pipeline);
    command
        .arg("cook")
        .arg("--source")
        .arg(run.source)
        .arg("--out")
        .arg(run.loose)
        .arg("--packs")
        .arg(run.packs)
        .args(["--cook", run.cook.target()])
        .arg("--cache")
        .arg(run.cache);
    if let Some(code) = run.code {
        command.arg("--code").arg(code);
    }
    if run.locked {
        command.arg("--locked");
    }
    if run.lock_held {
        command.arg("--lock-held");
    }
    if run.cook == Cook::Editor {
        command.arg("--editor");
    }
    if run.report {
        command.arg("--report");
    }
    if let Some(size) = run.cache_max {
        command.args(["--cache-max", size]);
    }
    workspace::run(&mut command)
}

/// Builds the pipeline and returns its executable: optimized, without paying for cross-crate LTO after
/// each cooker edit. Cargo reports the path, including custom target directories and suffixes.
///
/// `SAPPHIRE_COOKER_CXXFLAGS` is the cooker's own C++ flags, for a host whose compiler lacks what the
/// texture encoders' AVX2 kernels call (M4 C3): Steam Linux Runtime 3.0's GCC 10 has no
/// `_mm256_cvtsi256_si32`, which `tools/sapphire_pipeline/compat/gcc10_avx2.h` defines when forced in with
/// `-include`. Only the cooker takes them; the game builds with the runtime's compiler and flags as before.
pub fn pipeline() -> anyhow::Result<PathBuf> {
    let flags = std::env::var_os("SAPPHIRE_COOKER_CXXFLAGS").filter(|flags| !flags.is_empty());
    let env: Vec<(&str, std::ffi::OsString)> = flags.into_iter().map(|flags| ("CXXFLAGS", flags)).collect();
    workspace::build_binary(
        &CargoBuild {
            package: "sapphire_pipeline",
            target: None,
            profile: BuildProfile::Tools,
            features: &[],
            env: &env,
        },
        "sapphire_pipeline",
    )
}

/// `cargo xtask content-check` (M6 T6): generates whatever sources are missing, then has the pipeline print
/// everything wrong with `content/` by document and field, as the editor's problems pane lists it, failing on any
/// problem, or with `files`, on theirs. Its cook goes to `target/content-check/` with a cache of its own, under a
/// lock of its own, so it cooks nothing into `target/content/` and waits for no cook of it.
pub fn check(cook: Cook, files: &[PathBuf]) -> anyhow::Result<()> {
    anyhow::ensure!(
        cook != Cook::Editor,
        "content-check cooks as desktop or mobile; the editor's cook adds no rules"
    );
    let pipeline = pipeline()?;
    generate(&pipeline)?;
    let scratch = check_dir();
    fs::create_dir_all(&scratch)?;
    let lock = workspace::lock_file(&scratch.join("check.lock"))?;
    workspace::wait_for_lock(&lock, File::try_lock, File::lock, "to finish its content check")?;
    let mut command = Command::new(&pipeline);
    command
        .arg("content-check")
        .arg("--source")
        .arg(workspace::root().join(SOURCE_DIR))
        .arg("--out")
        .arg(scratch.join("loose").join(cook.name()))
        .args(["--cook", cook.target()])
        .arg("--cache")
        .arg(scratch.join("cache"));
    if workspace::locked() {
        command.arg("--locked");
    }
    // Named from where it was run, as a hook names them from the checkout's root.
    for file in files {
        command.arg(std::path::absolute(file)?);
    }
    // The pipeline's own code for "it ran and found problems" (`content_check::FOUND_PROBLEMS`), passed on so the
    // hook tells that from a check that couldn't run.
    const FOUND_PROBLEMS: i32 = 3;
    let status = command.status().map_err(|error| anyhow!("running {}: {error}", pipeline.display()))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(FOUND_PROBLEMS) => std::process::exit(FOUND_PROBLEMS),
        _ => anyhow::bail!("{} content-check failed: {status}", pipeline.display()),
    }
}

/// Where `content-check`'s cook goes: `target/content-check/`, beside `target/content/` and never in it.
fn check_dir() -> PathBuf {
    workspace::output_dir().join("content-check")
}

/// The lock generation runs under: `target/content/generate.lock`.
fn generate_lock() -> PathBuf {
    workspace::output_dir().join("content").join("generate.lock")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_package_snapshot_releases_the_live_cook_before_compilation() {
        let root = std::env::temp_dir().join(format!("xtask-snapshot-{}", std::process::id()));
        workspace::remove_dir_if_exists(&root).unwrap();
        for cook in [Cook::Desktop, Cook::Mobile] {
            let dir = root.join(cook.to_string());
            let out = root.join("snapshot");
            fs::create_dir_all(dir.join("documents")).unwrap();
            fs::create_dir_all(out.join("stale")).unwrap();
            fs::write(dir.join("shared.spack"), "old").unwrap();
            fs::write(dir.join("documents/flags.ron"), "flags").unwrap();
            fs::write(dir.join("release.smanifest"), "original").unwrap();
            let lock = workspace::lock_file(&dir.with_extension("lock")).unwrap();
            let writer = workspace::lock_file(&dir.with_extension("lock")).unwrap();
            lock.lock_shared().unwrap();
            assert!(writer.try_lock().is_err());
            let alias = lock.try_clone().unwrap();
            Cooked { dir: dir.clone(), lock }.snapshot(&out).unwrap();
            writer.try_lock().unwrap();
            drop(alias);
            fs::write(dir.join("shared.spack"), "new").unwrap();
            fs::write(dir.join("release.smanifest"), "updated").unwrap();
            assert_eq!(fs::read_to_string(out.join("release.smanifest")).unwrap(), "original");
            assert_eq!(fs::read_to_string(out.join("shared.spack")).unwrap(), "old");
            assert_eq!(fs::read_to_string(out.join("documents/flags.ron")).unwrap(), "flags");
            assert!(!out.join("stale").exists());
        }
        workspace::remove_dir_if_exists(&root).unwrap();
    }

    #[test]
    fn a_content_check_cooks_beside_the_content_and_never_in_it() {
        let check = check_dir();
        assert!(!check.starts_with(cooked_dir(Cook::Desktop).parent().unwrap()), "{}", check.display());
        assert_eq!(check.parent(), cooked_dir(Cook::Desktop).parent().unwrap().parent());
    }

    #[test]
    fn parses_cooks_and_places_their_output() {
        assert_eq!("desktop".parse::<Cook>().unwrap(), Cook::Desktop);
        assert_eq!("mobile".parse::<Cook>().unwrap(), Cook::Mobile);
        assert_eq!("editor".parse::<Cook>().unwrap(), Cook::Editor);
        assert_eq!(Cook::Editor.target(), "desktop", "a desktop cook, with more");
        assert!("console".parse::<Cook>().is_err());
        assert!(cooked_dir(Cook::Editor).ends_with("target/content/editor"));
        assert!(cooked_dir(Cook::Mobile).ends_with("target/content/mobile"));
        assert!(loose_dir(Cook::Mobile).ends_with("target/content/loose/mobile"));
        assert!(cache_dir().ends_with("target/content/cache"));
        assert!(generate_lock().ends_with("target/content/generate.lock"));
    }
}
