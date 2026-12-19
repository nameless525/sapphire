//! Run the native test-fast executables. Keep one package's fixtures serial, including its
//! custom harnesses, which get the same empty argument list as an ordinary test-fast run.

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;

use anyhow::{Context as _, ensure};
use serde::Deserialize;

use crate::workspace;

#[derive(Deserialize)]
struct Profile {
    test: bool,
}

#[derive(Deserialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
enum CargoEvent {
    CompilerArtifact { profile: Profile, manifest_path: PathBuf, executable: Option<PathBuf> },
    BuildScriptExecuted,
    CompilerMessage,
    BuildFinished { success: bool },
}

fn packages(messages: &str) -> anyhow::Result<BTreeMap<PathBuf, Vec<PathBuf>>> {
    let mut tests = BTreeMap::<PathBuf, Vec<PathBuf>>::new();
    let mut finished = false;
    for line in messages.lines() {
        ensure!(!finished, "unexpected output after Cargo finished");
        match serde_json::from_str(line).context("invalid Cargo message")? {
            CargoEvent::CompilerArtifact { profile, manifest_path, executable } if profile.test => {
                let exe = executable.context("Cargo reported a test without an executable")?;
                ensure!(
                    exe.is_absolute() && manifest_path.is_absolute() && manifest_path.ends_with("Cargo.toml"),
                    "expected absolute executable and manifest paths"
                );
                let dir = manifest_path.parent().context("missing package directory")?;
                tests.entry(dir.to_owned()).or_default().push(exe);
            }
            CargoEvent::BuildFinished { success } => {
                ensure!(success, "test build failed");
                finished = true;
            }
            CargoEvent::CompilerArtifact { .. }
            | CargoEvent::CompilerMessage
            | CargoEvent::BuildScriptExecuted => {}
        }
    }
    ensure!(finished && !tests.is_empty(), "incomplete build or no test executables");
    Ok(tests)
}

fn run_one(dir: &Path, exe: &Path, threads: &OsStr) -> anyhow::Result<bool> {
    eprintln!("Running {}", exe.display());
    let mut child = Command::new(exe)
        .current_dir(dir)
        .env("CARGO_MANIFEST_DIR", dir)
        .env("CARGO_MANIFEST_PATH", dir.join("Cargo.toml"))
        .env("RUST_TEST_THREADS", threads)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    // A long test's warning must reach the console before the executable finishes.
    let stream = child.stdout.take().expect("piped test output");
    let result = report(exe, BufReader::new(stream));
    let status = child.wait()?;
    ensure!(status.success(), "{status}");
    result
}

fn report(exe: &Path, mut output: impl BufRead) -> anyhow::Result<bool> {
    let mut line = format!("[{}] ", exe.file_name().unwrap_or_default().to_string_lossy()).into_bytes();
    let prefix = line.len();
    let mut ran = false;
    while output.read_until(b'\n', &mut line)? != 0 {
        std::io::stdout().lock().write_all(&line)?;
        // Some binaries legitimately have zero tests. Require a nonempty libtest run somewhere.
        ran |= std::str::from_utf8(&line[prefix..])
            .ok()
            .and_then(|line| line.strip_prefix("test result: ok. "))
            .and_then(|rest| rest.split_once(" passed;"))
            .is_some_and(|(count, _)| count.parse::<usize>().is_ok_and(|n| n > 0));
        line.truncate(prefix);
    }
    Ok(ran)
}

pub fn run() -> anyhow::Result<()> {
    ensure!(env::var_os("CARGO_BUILD_TARGET").is_none(), "test-parallel requires a native host build");
    let messages = workspace::output(
        workspace::cargo("test-fast").args(["--no-run", "--message-format=json-render-diagnostics"]),
    )?;
    let mut jobs: Vec<_> = packages(&messages)?.into_iter().collect();
    // Start the longest suites first. Each has few binaries but minutes of work.
    jobs.sort_by_key(|(dir, bins)| {
        let heavy = matches!(
            dir.file_name().and_then(OsStr::to_str),
            Some("sapphire_pipeline" | "sapphire_document" | "sapphire_cues")
        );
        (heavy, bins.len())
    });
    let count: usize = jobs.iter().map(|(_, bins)| bins.len()).sum();
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let workers = cores.min(jobs.len()).min(if cores >= 10 { 4 } else { 3 });
    let threads =
        env::var_os("RUST_TEST_THREADS").unwrap_or_else(|| cores.div_ceil(workers).to_string().into());
    let queue = Mutex::new(jobs);
    let results = Mutex::new((Vec::new(), false));
    thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let job = queue.lock().expect("work queue").pop();
                    let Some((dir, mut bins)) = job else { break };
                    bins.sort_unstable();
                    for exe in bins {
                        let result = run_one(&dir, &exe, &threads)
                            .map_err(|error| format!("{} failed: {error:#}", exe.display()))
                            .inspect_err(|message| eprintln!("{message}"));
                        let mut totals = results.lock().expect("test results");
                        match result {
                            Ok(ran) => totals.1 |= ran,
                            Err(message) => totals.0.push(message),
                        }
                    }
                }
            });
        }
    });
    let (failed, ran) = results.into_inner().expect("test results");
    ensure!(failed.is_empty(), "{} of {count} test binaries failed\n{}", failed.len(), failed.join("\n"));
    ensure!(ran, "no tests passed across {count} binaries");
    eprintln!("All {count} test binaries succeeded.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_complete_build_with_test_executables_can_run() {
        let dir = workspace::root().join("xtask");
        let exe = dir.join("sample");
        let artifact = |test: bool, executable: Option<&Path>| {
            serde_json::json!({
                "reason": "compiler-artifact", "manifest_path": dir.join("Cargo.toml"),
                "profile": { "test": test }, "executable": executable,
            })
        };
        let built = artifact(true, Some(&exe));
        let other = artifact(false, Some(&exe));
        let done = r#"{"reason":"build-finished","success":true}"#;
        let valid = format!("{built}\n{other}\n{done}\n");
        assert_eq!(packages(&valid).unwrap(), BTreeMap::from([(dir.clone(), vec![exe])]));
        for messages in [
            format!("{built}\n{{}}\n{done}"),
            format!("{other}\n{done}"),
            format!("{}\n{done}", artifact(true, None)),
            built.to_string(),
            valid + "unexpected output",
        ] {
            assert!(packages(&messages).is_err());
        }
    }
}
