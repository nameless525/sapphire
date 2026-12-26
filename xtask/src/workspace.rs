//! Workspace paths and process helpers shared by every command.

use std::ffi::{OsStr, OsString};
use std::fs::{File, TryLockError};
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, bail, ensure};
use serde::Deserialize;

use crate::os_litter::is_os_litter;

/// The workspace root (the parent of `xtask/`).
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask lives inside the workspace").to_owned()
}

/// Where xtask writes cooked content and bundles: `<root>/target`, independent of
/// `CARGO_TARGET_DIR`, so the paths in docs and scripts stay stable.
pub fn output_dir() -> PathBuf {
    root().join("target")
}

static LOCKED: AtomicBool = AtomicBool::new(false);

/// Makes every cargo command xtask runs pass `--locked`, and the content cook refuse to
/// create sidecars (`cargo xtask --locked …`): nothing a locked run builds may change a
/// tracked file.
pub fn set_locked(locked: bool) {
    LOCKED.store(locked, Ordering::Relaxed);
}

/// Whether xtask was given `--locked`.
pub fn locked() -> bool {
    LOCKED.load(Ordering::Relaxed)
}

// Cargo run exports xtask's own package identity. Build scripts that track these
// variables (notably ring) otherwise rebuild when switching between xtask and Cargo.
// The inner Cargo still supplies the actual package's identity to each build script.
const OUTER_PACKAGE: &[&str] = &[
    "CARGO_MANIFEST_DIR",
    "CARGO_MANIFEST_PATH",
    "CARGO_PKG_NAME",
    "CARGO_PKG_VERSION",
    "CARGO_PKG_VERSION_MAJOR",
    "CARGO_PKG_VERSION_MINOR",
    "CARGO_PKG_VERSION_PATCH",
    "CARGO_PKG_VERSION_PRE",
];

/// `cargo <subcommand>` run from the workspace root with the cargo that runs xtask, plus
/// `--locked` when xtask was given it.
pub fn cargo(subcommand: &str) -> Command {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.current_dir(root()).arg(subcommand);
    for key in OUTER_PACKAGE {
        command.env_remove(key);
    }
    if locked() {
        command.arg("--locked");
    }
    command
}

/// Runs `command`, streaming its output, and fails unless it exits successfully.
pub fn run(command: &mut Command) -> anyhow::Result<()> {
    eprintln!("$ {}", describe(command));
    let status = command.status().with_context(|| format!("failed to start `{}`", describe(command)))?;
    ensure!(status.success(), "`{}` failed ({status})", describe(command));
    Ok(())
}

/// Runs `command` and returns its stdout; stderr streams through.
pub fn output(command: &mut Command) -> anyhow::Result<String> {
    let output = command
        .stderr(Stdio::inherit())
        .output()
        .with_context(|| format!("failed to start `{}`", describe(command)))?;
    ensure!(output.status.success(), "`{}` failed ({})", describe(command), output.status);
    String::from_utf8(output.stdout)
        .with_context(|| format!("`{}` printed non-UTF-8 output", describe(command)))
}

/// Cargo profiles selected by xtask. Tool builds do not change app release or shipping policy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuildProfile {
    Dev,
    Release,
    /// Optimized offline tools without cross-crate LTO, in Cargo's separate `tools` directory.
    Tools,
    /// Store builds (`xtask package`): fat LTO, one codegen unit, `panic = "abort"`, and limited debug
    /// information (functions, inlined calls and lines, without types or variables) kept from the same link
    /// (a dSYM, a PDB, or the unstripped ELF).
    Shipping,
}

impl BuildProfile {
    /// The app profile requested by the existing `--release` switch.
    pub fn app(release: bool) -> Self {
        if release { Self::Release } else { Self::Dev }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Dev => "dev",
            Self::Release => "release",
            Self::Tools => "tools",
            Self::Shipping => "shipping",
        }
    }
}

/// A package to build with cargo.
pub struct CargoBuild<'a> {
    pub package: &'a str,
    /// Rust target triple; `None` builds for the host.
    pub target: Option<&'a str>,
    pub profile: BuildProfile,
    /// Cargo features to enable on the package, such as an app's `dev`.
    pub features: &'a [String],
    /// Extra environment for cargo and everything it runs: build scripts, CMake, the linker.
    pub env: &'a [(&'a str, OsString)],
}

impl CargoBuild<'_> {
    /// `cargo <subcommand>` for this package, reporting artifacts as JSON for
    /// [`build_artifact`]. Append target-selection flags, then any `-- <rustc args>`.
    pub fn command(&self, subcommand: &str) -> Command {
        let mut command = cargo(subcommand);
        command.args(["--package", self.package, "--message-format=json-render-diagnostics"]);
        command.envs(self.env.iter().map(|(name, value)| (name, value)));
        if let Some(target) = self.target {
            command.args(["--target", target]);
        }
        command.args(["--profile", self.profile.name()]);
        if !self.features.is_empty() {
            command.args(["--features", &self.features.join(",")]);
        }
        command
    }
}

/// Builds binary `bin` and returns the path of its executable.
pub fn build_binary(build: &CargoBuild<'_>, bin: &str) -> anyhow::Result<PathBuf> {
    let mut command = build.command("build");
    command.args(["--bin", bin]);
    build_artifact(&mut command, bin, |artifact| {
        let is_bin = artifact.target.name == bin && artifact.target.kind.iter().any(|kind| kind == "bin");
        if is_bin { artifact.executable } else { None }
    })
}

/// Runs a cargo build from [`CargoBuild::command`] and returns the output file `pick`
/// selects from the artifacts cargo reports (the last one, if several match), wherever
/// `CARGO_TARGET_DIR` and the profile put it. `what` names the build in errors.
pub fn build_artifact(
    command: &mut Command,
    what: &str,
    mut pick: impl FnMut(Artifact) -> Option<PathBuf>,
) -> anyhow::Result<PathBuf> {
    eprintln!("$ {}", describe(command));
    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .with_context(|| format!("failed to start `{}`", describe(command)))?;

    // Diagnostics are rendered to stderr; stdout carries one JSON message per line.
    let stdout = child.stdout.take().expect("stdout is piped");
    let mut picked = None;
    for line in BufReader::new(stdout).lines() {
        let line = line.context("failed to read cargo output")?;
        if let Ok(CargoMessage::CompilerArtifact(artifact)) = serde_json::from_str(&line)
            && let Some(path) = pick(artifact)
        {
            picked = Some(path);
        }
    }
    let status = child.wait()?;
    ensure!(status.success(), "building `{what}` failed ({status})");
    match picked {
        Some(path) => Ok(path),
        None => bail!("cargo built `{what}` but reported no matching artifact"),
    }
}

#[derive(Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
enum CargoMessage {
    CompilerArtifact(Artifact),
    #[serde(other)]
    Other,
}

/// A `compiler-artifact` message: one compiled target and the files it produced.
#[derive(Deserialize)]
pub struct Artifact {
    pub target: ArtifactTarget,
    pub filenames: Vec<PathBuf>,
    pub executable: Option<PathBuf>,
}

#[derive(Deserialize)]
pub struct ArtifactTarget {
    pub name: String,
    pub kind: Vec<String>,
}

/// Recursively copies a directory tree, but for the files an OS leaves in one, so no package holds them.
pub fn copy_dir(from: &Path, to: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("failed to create {}", to.display()))?;
    for entry in std::fs::read_dir(from).with_context(|| format!("failed to read {}", from.display()))? {
        let entry = entry?;
        let (source, dest) = (entry.path(), to.join(entry.file_name()));
        if is_os_litter(&source) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            copy_dir(&source, &dest)?;
        } else {
            std::fs::copy(&source, &dest)
                .with_context(|| format!("failed to copy {} to {}", source.display(), dest.display()))?;
        }
    }
    Ok(())
}

/// Deletes a directory tree if it exists.
pub fn remove_dir_if_exists(dir: &Path) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(e).with_context(|| format!("failed to remove {}", dir.display()))
        }
        _ => Ok(()),
    }
}

/// Opens a lock file, making it if it's missing and never truncating it, because another process may hold
/// its lock and Windows needn't let a truncation through one.
pub fn lock_file(path: &Path) -> anyhow::Result<File> {
    File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .with_context(|| format!("failed to open {}", path.display()))
}

/// Wrap a file after locking it. A concurrent child launch can briefly inherit a
/// duplicate descriptor, so closing our copy alone can leave the next run locked out.
#[must_use]
pub struct HeldLock(pub File);

impl Drop for HeldLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Takes a lock with `try_lock`, falling back to the blocking `lock` with a message when
/// another xtask run holds it: "waiting for another xtask run `until`...".
pub fn wait_for_lock(
    file: &File,
    try_lock: fn(&File) -> Result<(), TryLockError>,
    lock: fn(&File) -> std::io::Result<()>,
    until: &str,
) -> anyhow::Result<()> {
    match try_lock(file) {
        Ok(()) => Ok(()),
        Err(TryLockError::WouldBlock) => {
            eprintln!("waiting for another xtask run {until}...");
            Ok(lock(file)?)
        }
        Err(TryLockError::Error(error)) => Err(error).context("failed to take a lock"),
    }
}

/// `command` as a shell line, with the environment it sets, for `--dry-run`.
pub fn shell_line(command: &Command) -> String {
    let env = command.get_envs().filter_map(|(name, value)| {
        Some(format!("{}={}", name.to_string_lossy(), shell_word(&value?.to_string_lossy())))
    });
    let program = std::iter::once(command.get_program()).chain(command.get_args());
    env.chain(program.map(|arg| shell_word(&arg.to_string_lossy()))).collect::<Vec<_>>().join(" ")
}

/// Quotes `word` for a POSIX shell when it needs it.
fn shell_word(word: &str) -> String {
    let plain =
        !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:,+@%".contains(c));
    if plain { word.to_owned() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

fn describe(command: &Command) -> String {
    let program = Path::new(command.get_program())
        .file_name()
        .map_or_else(|| command.get_program().to_string_lossy(), OsStr::to_string_lossy);
    std::iter::once(program)
        .chain(command.get_args().map(OsStr::to_string_lossy))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_trees_and_removes_them() {
        let scratch = std::env::temp_dir().join(format!("xtask-copy-{}", std::process::id()));
        let (from, to) = (scratch.join("from"), scratch.join("to"));
        std::fs::create_dir_all(from.join("a/b")).unwrap();
        std::fs::write(from.join("a/b/c.txt"), "c").unwrap();
        std::fs::write(from.join("top.txt"), "top").unwrap();

        copy_dir(&from, &to).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("a/b/c.txt")).unwrap(), "c");
        assert_eq!(std::fs::read_to_string(to.join("top.txt")).unwrap(), "top");

        remove_dir_if_exists(&scratch).unwrap();
        assert!(!scratch.exists());
        remove_dir_if_exists(&scratch).unwrap();
    }

    #[test]
    fn a_copy_leaves_out_what_an_os_wrote() {
        let scratch = std::env::temp_dir().join(format!("xtask-copy-litter-{}", std::process::id()));
        remove_dir_if_exists(&scratch).unwrap();
        let (from, to) = (scratch.join("from"), scratch.join("to"));
        std::fs::create_dir_all(from.join("documents")).unwrap();
        for name in ["shared.spack", ".DS_Store", "documents/Thumbs.db", "documents/desktop.ini"] {
            std::fs::write(from.join(name), name).unwrap();
        }

        copy_dir(&from, &to).unwrap();
        assert!(to.join("shared.spack").is_file());
        assert!(!to.join(".DS_Store").exists());
        assert_eq!(std::fs::read_dir(to.join("documents")).unwrap().count(), 0);
        remove_dir_if_exists(&scratch).unwrap();
    }

    #[test]
    fn reads_artifact_messages() {
        let artifact = r#"{"reason":"compiler-artifact","target":{"name":"app","kind":["lib"],
            "crate_types":["cdylib"]},"filenames":["/t/libapp.so"],"executable":null,"fresh":true}"#;
        let Ok(CargoMessage::CompilerArtifact(artifact)) = serde_json::from_str(artifact) else {
            panic!("not read as an artifact");
        };
        assert_eq!((artifact.target.name.as_str(), artifact.target.kind), ("app", vec!["lib".to_owned()]));
        assert_eq!(artifact.filenames, [PathBuf::from("/t/libapp.so")]);
        let finished = serde_json::from_str(r#"{"reason":"build-finished","success":true}"#);
        assert!(matches!(finished, Ok(CargoMessage::Other)));

        // The binary path is Cargo's, not a guessed `target/release` path: custom profiles and
        // CARGO_TARGET_DIR can move it independently of the checkout's cooked-content directory.
        let executable = r#"{"reason":"compiler-artifact","target":{"name":"sapphire_pipeline",
            "kind":["bin"]},"filenames":["/separate cache/tools/sapphire_pipeline.exe"],
            "executable":"/separate cache/tools/sapphire_pipeline.exe","fresh":true}"#;
        let Ok(CargoMessage::CompilerArtifact(artifact)) = serde_json::from_str(executable) else {
            panic!("not read as a binary artifact");
        };
        assert_eq!(artifact.executable, Some(PathBuf::from("/separate cache/tools/sapphire_pipeline.exe")));
    }

    #[test]
    fn tool_profiles_do_not_change_app_targets_or_features() {
        let features = ["dev".to_owned()];
        let env = [("SDKROOT", OsString::from("/sdk with spaces"))];
        for (profile, expected) in [
            (BuildProfile::app(false), "dev"),
            (BuildProfile::app(true), "release"),
            (BuildProfile::Tools, "tools"),
        ] {
            let command = CargoBuild {
                package: "test_app",
                target: Some("aarch64-apple-ios-sim"),
                profile,
                features: &features,
                env: &env,
            }
            .command("rustc");
            let args: Vec<_> = command.get_args().map(|arg| arg.to_str().unwrap()).collect();
            assert!(args.windows(2).any(|pair| pair == ["--profile", expected]));
            assert!(!args.contains(&"--release"));
            assert!(args.windows(2).any(|pair| pair == ["--target", "aarch64-apple-ios-sim"]));
            assert!(args.windows(2).any(|pair| pair == ["--features", "dev"]));
            assert_eq!(command.get_current_dir(), Some(root().as_path()));
            assert_eq!(
                command.get_envs().filter(|(_, value)| value.is_some()).collect::<Vec<_>>(),
                [(OsStr::new("SDKROOT"), Some(OsStr::new("/sdk with spaces")))]
            );
        }
    }

    #[test]
    fn nested_cargo_does_not_export_xtasks_package_identity() {
        let command = cargo("build");
        let mut removed: Vec<_> =
            command.get_envs().filter_map(|(key, value)| value.is_none().then_some(key)).collect();
        removed.sort_unstable();
        assert_eq!(removed, OUTER_PACKAGE);
    }

    #[test]
    fn prints_dry_run_shell_lines() {
        let mut command = Command::new("/bin/app");
        command.args(["--frames", "it's here"]).env("SAPPHIRE_CONTENT_DIR", "/t/content dir");
        assert_eq!(
            shell_line(&command),
            r"SAPPHIRE_CONTENT_DIR='/t/content dir' /bin/app --frames 'it'\''s here'"
        );
    }

    #[test]
    fn describes_commands_without_full_program_paths() {
        let mut command = Command::new("/usr/bin/xcrun");
        command.args(["simctl", "list"]);
        assert_eq!(describe(&command), "xcrun simctl list");
    }
}
