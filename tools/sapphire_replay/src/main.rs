//! The replay runner's command line: see the library's docs. `cargo xtask replay` runs it.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context as _, bail};
use sapphire_core::alloc::CountingAllocator;
use sapphire_gameplay::replay::{ARCHITECTURE, Scenario};
use sapphire_playtest::{Kept, REPORT_FILE, Report};
use sapphire_replay::{Record, SCENARIOS, Suite, check, list, record, values_help};

/// What gate 4 reads: the suite refuses to run without it. Every allocation in this process counts,
/// and the gate looks only at the simulation thread's, inside its steps.
#[global_allocator]
static GLOBAL: CountingAllocator<std::alloc::System> = CountingAllocator::new(std::alloc::System);

const USAGE: &str = "\
Usage:
  sapphire_replay check --dir <replays> --out <dir> [--update] [--replay <name>]
  sapphire_replay record <name> --dir <replays> --out <dir> --scenario <name> --script <name>
                         [--ticks <n>] [--seed <n>]
  sapphire_replay list --dir <replays> --out <dir>
  sapphire_replay report --session <dir>
  sapphire_replay settle --session <dir> [--out <checks>]";

/// `--name value` pairs and bare flags, with anything else an error when they're all taken.
struct Args(Vec<String>);

impl Args {
    fn flag(&mut self, name: &str) -> bool {
        let found = self.0.iter().position(|arg| arg == name);
        found.map(|index| self.0.remove(index)).is_some()
    }

    fn value(&mut self, name: &str) -> anyhow::Result<Option<String>> {
        let Some(index) = self.0.iter().position(|arg| arg == name) else { return Ok(None) };
        anyhow::ensure!(
            self.0.get(index + 1).is_some_and(|value| !value.starts_with("--")),
            "{name} needs a value"
        );
        self.0.remove(index);
        Ok(Some(self.0.remove(index)))
    }

    fn required(&mut self, name: &str) -> anyhow::Result<String> {
        self.value(name)?.with_context(|| format!("{name} is required"))
    }

    fn number<T: std::str::FromStr>(&mut self, name: &str) -> anyhow::Result<Option<T>> {
        let Some(value) = self.value(name)? else { return Ok(None) };
        let number = value.parse().map_err(|_| anyhow::anyhow!("{name} expects a number, got {value:?}"))?;
        Ok(Some(number))
    }

    fn finish(self) -> anyhow::Result<()> {
        match self.0.first() {
            Some(arg) => bail!("unexpected argument `{arg}`"),
            None => Ok(()),
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> anyhow::Result<ExitCode> {
    let mut args = Args(std::env::args().skip(1).collect());
    anyhow::ensure!(!args.0.is_empty(), "no command given\n\n{USAGE}");
    if args.0.iter().take(2).any(|arg| arg == "--help" || arg == "-h") {
        writeln!(std::io::stdout().lock(), "{USAGE}")?;
        return Ok(ExitCode::SUCCESS);
    }
    // Gameplay's list can't name a script, which stands above it, or a zone code builds.
    let scenarios: &[Scenario] = &SCENARIOS;
    let command = args.0.remove(0);
    if command == "report" {
        let session = PathBuf::from(args.required("--session")?);
        args.finish()?;
        report(&session, scenarios)?;
        return Ok(ExitCode::SUCCESS);
    }
    if command == "settle" {
        let session = PathBuf::from(args.required("--session")?);
        let out = args.value("--out")?.map(PathBuf::from);
        args.finish()?;
        let kept = settle(&session)?;
        verify(&session, &kept, out.as_deref(), scenarios)?;
        return Ok(ExitCode::SUCCESS);
    }
    let directories = |args: &mut Args| -> anyhow::Result<_> {
        Ok((PathBuf::from(args.required("--dir")?), PathBuf::from(args.required("--out")?)))
    };
    match command.as_str() {
        "check" => {
            let (dir, out) = directories(&mut args)?;
            let update = args.flag("--update");
            let only = args.value("--replay")?;
            args.finish()?;
            let outcome = check(&Suite {
                dir: &dir,
                out: &out,
                update,
                only: only.as_deref(),
                scenarios,
                architecture: ARCHITECTURE,
            })?;
            for changed in &outcome.changed {
                eprintln!("CHANGED {changed}");
            }
            for left in &outcome.left {
                eprintln!("LEFT {left}");
            }
            if !outcome.left.is_empty() {
                eprintln!("{} replays left as they were", outcome.left.len());
            }
            if outcome.failures.is_empty() {
                return Ok(if outcome.left.is_empty() { ExitCode::SUCCESS } else { ExitCode::FAILURE });
            }
            for failure in &outcome.failures {
                eprintln!("FAILED {failure}");
            }
            eprintln!("{}", values_help(&outcome, &out, ARCHITECTURE));
            eprintln!("{} failures on {ARCHITECTURE}", outcome.failures.len());
            Ok(ExitCode::FAILURE)
        }
        "record" => {
            anyhow::ensure!(
                args.0.first().is_some_and(|name| !name.starts_with("--")),
                "record needs a name\n\n{USAGE}"
            );
            let name = args.0.remove(0);
            let (dir, out) = directories(&mut args)?;
            let scenario = args.required("--scenario")?;
            let script = args.required("--script")?;
            let ticks = args.number("--ticks")?;
            let seed = args.number("--seed")?;
            args.finish()?;
            record(&Record {
                dir: &dir,
                out: &out,
                name: &name,
                scenario: &scenario,
                script: &script,
                ticks,
                seed,
                scenarios,
                architecture: ARCHITECTURE,
            })?;
            Ok(ExitCode::SUCCESS)
        }
        "list" => {
            let (dir, _) = directories(&mut args)?;
            args.finish()?;
            list(&dir, scenarios)?;
            Ok(ExitCode::SUCCESS)
        }
        other => bail!("unknown command `{other}`\n\n{USAGE}"),
    }
}

/// A playtest's session, replayed and read out (M4 F2): the text on stdout, and the document beside the session.
/// Settles it first, so each mark's command has its run's file.
fn report(session: &std::path::Path, scenarios: &[Scenario]) -> anyhow::Result<()> {
    let kept = settle(session)?;
    let report = Report::of(session, kept, scenarios);
    let path = session.join(REPORT_FILE);
    sapphire_playtest::write_artifact(&path, report.to_ron()?.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    // The text is the command's output, for a pipe or a file: the rest of the tool talks on stderr.
    std::io::Write::write_all(&mut std::io::stdout().lock(), report.to_text().as_bytes())
        .context("writing the report")?;
    eprintln!("wrote {}", path.display());
    Ok(())
}

/// Writes each of a playtest session's runs as a file and its checksums, from its journal, as of the session's
/// last keep (M4 F3): so `check --dir <session>/runs/<n>` plays it. A run that doesn't read is named, and left.
fn settle(session: &std::path::Path) -> anyhow::Result<Kept> {
    let kept = Kept::read(session)?;
    kept.settle(session).with_context(|| format!("settling {}", session.display()))?;
    for (run, files) in kept.document.runs.iter().zip(&kept.runs) {
        if let Err(reason) = files {
            eprintln!("{}: run {} doesn't read: {reason}", session.display(), run.number);
        }
    }
    Ok(kept)
}

/// Unreadable runs were named by settlement. Fail the pull for those too, but leave
/// `report` free to describe the rest of a damaged session.
fn verify(
    session: &std::path::Path,
    kept: &Kept,
    out: Option<&std::path::Path>,
    scenarios: &[Scenario],
) -> anyhow::Result<()> {
    let architecture = &kept.document.device.architecture;
    let mut failed = 0;
    for (run, files) in kept.document.runs.iter().zip(&kept.runs) {
        if files.is_err() {
            failed += 1;
            continue;
        }
        let Some(out) = out else { continue };
        let verify_run = || -> anyhow::Result<()> {
            anyhow::ensure!(!architecture.is_empty(), "missing device architecture");
            anyhow::ensure!(
                architecture == ARCHITECTURE,
                "recorded on {architecture}, and this machine is {ARCHITECTURE}: replay on a host of the device's architecture"
            );
            let file = std::path::Path::new(&run.file);
            let name = file.file_stem().and_then(|name| name.to_str()).context("missing replay name")?;
            let dir = PathBuf::from(sapphire_playtest::RUNS_DIR).join(run.number.to_string());
            let outcome = check(&Suite {
                dir: &session.join(&dir),
                out: &out.join(&dir),
                only: Some(name),
                update: false,
                scenarios,
                architecture: ARCHITECTURE,
            })?;
            anyhow::ensure!(outcome.failures.is_empty(), "{}", outcome.failures.join(", "));
            Ok(())
        };
        if let Err(error) = verify_run() {
            eprintln!("{}: run {}: {error:#}", session.display(), run.number);
            failed += 1;
        }
    }
    anyhow::ensure!(
        failed == 0,
        "{failed} of {} committed runs failed in {}",
        kept.runs.len(),
        session.display()
    );
    Ok(())
}
