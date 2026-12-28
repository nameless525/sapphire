//! The benches at scale, behind `cargo xtask bench-scale` (M5 Z1): one batch that measures everything exit tests
//! 1, 2, 5, 6 and 7 ask to be measured, and the packages' costs on and off beside exit test 3, on each tier, at any
//! commit, and one report of it for spec §3.8, with a verdict for each exit test and tier (M5 Z2).
//!
//! - **The manifest** ([`manifest`], `bench/scale.ron`) lists every run as data: its sandbox arguments, tiers,
//!   frames, rounds, what it's read for, a pair's variants and the baseline run it stands beside. Adding a run
//!   is a line of it.
//! - **The plan:** each run on each tier, each variant, each round is a unit; units are packed in order into
//!   sittings, each one tier's and none longer than a whole-machine hold by the units' stated lengths
//!   ([`manifest::ScaleBench::sittings`]). A pair's variants for a round share a sitting, their order turned each
//!   round, so neither always runs first or on a cooler machine.
//! - **The runner** ([`run`]) runs one sitting, the next with anything left unless told which, and never takes
//!   a gate slot itself: the orchestrator wraps each sitting in `slot --all --load 8`. Each unit writes
//!   `<unit>.log`, a trace where its run takes one, and `<unit>.status` with its exit, its time and the load at
//!   its start and end ([`status`]). A complete unit is skipped, so a batch cut short goes on where it stopped,
//!   and the folder is the commit's (`target/bench-scale/<commit>/`, never committed). Runs of counts alone
//!   (`--draw-every`) aren't timed and run apart, in an ordinary slot ([`Select::Counts`]).
//! - **Devices** (M5 Z2): a run naming `devices` walks on the iOS Simulator or the Android emulator instead
//!   ([`run_on_device`]), each unit through a launcher (`cargo xtask bench-scale launch`) on a device
//!   `cargo xtask bench-scale device` booted, into the same folder as `<run>.<tier>.<device>.r<n>`; its verdicts
//!   are lines of their own, by counts alone.
//! - **Load limits** (M6 Z3, [`limits`]): each sitting holds one tier and one kind of run (fights, nature, the
//!   rest), each tier and kind's first sitting planned first; `calibrate` reads their end loads into the folder's
//!   `load-limits.ron`, to which the report holds each end, and each start but a sitting's first.
//! - **The report** ([`report`]) reads a folder's logs into Markdown.
//!
//! Nothing here reads a time it then compares: the bench reads its own frames, and the runner's wall clock only
//! bounds a unit and records how long it took.

pub mod limits;
pub mod log;
pub mod manifest;
pub mod preparation;
pub mod reference;
pub mod report;
pub mod status;

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use sapphire_core::log::{DEFAULT_FILTER, FILTER_ENV};
use sapphire_time::Stopwatch;

use self::manifest::{Cook, ScaleBench, Sitting, Smoke, Unit};
use self::status::Status;
use crate::scenes::{CONTENT_DIR_ENV, run_with_deadline};

/// The manifest's place, relative to the workspace root.
pub const MANIFEST: &str = "bench/scale.ron";

/// Where the runner finds and puts things.
pub struct Paths {
    /// The release `dev` sandbox (the district opens only in a `dev` build).
    pub sandbox: PathBuf,
    /// Each cook's folder: the shipped packs with the preset's district beside them.
    pub desktop: PathBuf,
    pub mobile: PathBuf,
    /// The replays `prepare` recorded, which `{replays}` in a run's arguments names.
    pub replays: PathBuf,
    /// The commit's folder: every unit's log, trace and status.
    pub out: PathBuf,
}

/// Which units a `run` runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Select {
    /// The first sitting with a unit left.
    Next,
    /// The sitting of this number, from 1.
    Sitting(usize),
    /// The sittings from the first number to the second, both included, under one whole-machine hold (M6 Z3):
    /// before each sitting's opening unit the runner waits for the load to fall under the manifest's bound.
    Sittings(usize, usize),
    /// Every run of counts alone, not timed.
    Counts,
}

/// The plan as text: each sitting's tier, kind, units, minutes and runs, with what's done, the minutes by tier and
/// whether the window's load limits are calibrated.
pub fn plan(manifest: &ScaleBench, smoke: Option<Smoke>, paths: Option<&Paths>) -> String {
    let sittings = manifest.sittings(smoke);
    let complete = |unit: &Unit| paths.is_some_and(|paths| done(&paths.out, unit));
    let mut text = String::new();
    let mut by_tier = vec![(0_u32, 0_u32, 0_usize); manifest.tiers.len()];
    for (index, sitting) in sittings.iter().enumerate() {
        let left = sitting.units.iter().filter(|unit| !complete(unit)).count();
        let tier = &mut by_tier[sitting.tier];
        tier.0 += 1;
        tier.1 += sitting.seconds();
        tier.2 += usize::from(left > 0);
        // What it runs, so a window's sittings are picked by the runs they settle (M6 Z3).
        let mut runs: Vec<String> = sitting
            .units
            .iter()
            .map(|unit| format!("{} r{}", manifest.runs[unit.run].name, unit.round))
            .collect();
        runs.dedup();
        let _ = writeln!(
            text,
            "sitting {:>2} {:<13} {:<8} {:>4.1} min  {:>2} units: {}{}{}",
            index + 1,
            manifest.tiers[sitting.tier].name,
            sitting.kind.name(),
            f64::from(sitting.seconds()) / 60.0,
            sitting.units.len(),
            runs.join(", "),
            if sitting.calibrates { "  (calibrates)" } else { "" },
            if left == 0 && paths.is_some() {
                "  done".to_owned()
            } else if left < sitting.units.len() {
                format!("  {left} left")
            } else {
                String::new()
            }
        );
    }
    let _ = writeln!(text, "by tier:");
    for (tier, (count, seconds, left)) in manifest.tiers.iter().zip(by_tier) {
        // What the tier's own runs add, such as exit test 2's pools: `streaming: --texture-pool 333`.
        let own: Vec<String> = manifest
            .runs
            .iter()
            .filter_map(|run| Some(format!("{}: {}", run.name, run.tier_args.get(&tier.name)?.join(" "))))
            .collect();
        let _ = writeln!(
            text,
            "  {:<13} {} {} cook, {count} sittings, {:.0} min{}{}",
            tier.name,
            smoke.map_or(tier.size.as_str(), |smoke| smoke.size),
            tier.cook.name(),
            f64::from(seconds) / 60.0,
            if paths.is_some() { format!(", {left} with units left") } else { String::new() },
            if own.is_empty() { String::new() } else { format!("; {}", own.join(", ")) }
        );
    }
    let total: u32 = sittings.iter().map(Sitting::seconds).sum();
    let counting = manifest.counting(smoke);
    let _ = writeln!(
        text,
        "{} sittings, {:.0} min by the units' stated lengths; {} units of counts alone ({:.0} min, an ordinary slot)",
        sittings.len(),
        f64::from(total) / 60.0,
        counting.len(),
        f64::from(counting.iter().map(|unit| unit.seconds).sum::<u32>()) / 60.0
    );
    // The load limits (M6 Z3): a window runs the calibrating sittings first, then `calibrate`.
    let calibrating = sittings.iter().filter(|sitting| sitting.calibrates).count();
    match paths.and_then(|paths| limits::LoadLimits::read(&paths.out)) {
        Some(limits) => {
            let _ = writeln!(text, "calibrated: {} load limits in {}", limits.limits.len(), limits::FILE);
        }
        None => {
            let _ = writeln!(
                text,
                "not calibrated: run sittings 1 to {calibrating} first (each tier and kind's first), then \
                 `cargo xtask bench-scale calibrate`; until then a unit's end load only warns, and every start \
                 is held to {}",
                manifest.load_bound
            );
        }
    }
    text
}

/// Runs what `select` names, skipping complete units. Returns one line for each unit that failed.
pub fn run(
    manifest: &ScaleBench,
    paths: &Paths,
    select: Select,
    smoke: Option<Smoke>,
) -> Result<Vec<String>, String> {
    crate::output_paths::disjoint(&paths.out, &[&paths.sandbox, &paths.desktop, &paths.mobile])?;
    fs::create_dir_all(&paths.out).map_err(|e| format!("failed to create {}: {e}", paths.out.display()))?;
    let sittings = manifest.sittings(smoke);
    let stamp = preparation::bind(manifest, paths, smoke)?;
    let held: Vec<Vec<Unit>> = match select {
        Select::Counts => vec![manifest.counting(smoke)],
        Select::Sitting(number) => {
            let sitting = sittings
                .get(number.wrapping_sub(1))
                .ok_or_else(|| format!("there are {} sittings; no sitting {number}", sittings.len()))?;
            vec![sitting.units.clone()]
        }
        Select::Sittings(first, last) => {
            if first == 0 || last < first || last > sittings.len() {
                return Err(format!("there are {} sittings; no sittings {first} to {last}", sittings.len()));
            }
            sittings[first - 1..last].iter().map(|sitting| sitting.units.clone()).collect()
        }
        Select::Next => {
            match sittings.iter().position(|sitting| sitting.units.iter().any(|unit| !done(&paths.out, unit)))
            {
                Some(index) => {
                    eprintln!("sitting  {} of {}", index + 1, sittings.len());
                    vec![sittings[index].units.clone()]
                }
                None => {
                    eprintln!("every sitting is complete in {}", paths.out.display());
                    return Ok(Vec::new());
                }
            }
        }
    };
    let clock = Stopwatch::start();
    let mut failures = Vec::new();
    // A sitting's first unit run is the one `slot --load 8` let start (or, over a range, the one the runner waited
    // for), held to the manifest's bound; each after it starts as the one before ended, held to its kind's limit
    // where the window is calibrated (M6 Z3).
    let limits = limits::LoadLimits::read(&paths.out);
    let mut units = 0;
    for sitting in &held {
        let mut opened = select != Select::Counts;
        for unit in sitting {
            if done(&paths.out, unit) {
                eprintln!("skipped  {} (complete; move its files to void/ to run it again)", unit.name);
                continue;
            }
            if opened && matches!(select, Select::Sittings(..)) {
                wait_for_quiet(manifest.load_bound, load, Duration::from_secs(1), QUIET_POLLS)?;
            }
            let tier = &manifest.tiers[unit.tier].name;
            let kind = manifest.runs[unit.run].kind();
            let start = (select != Select::Counts)
                .then(|| (opened, limits::bounds(manifest, limits.as_ref(), tier, kind, opened).0));
            opened = false;
            units += 1;
            if let Some(failure) = run_unit(manifest, paths, unit, start, smoke, &stamp)? {
                failures.push(failure);
            }
        }
    }
    let left: Vec<&Sitting> =
        sittings.iter().filter(|sitting| sitting.units.iter().any(|unit| !done(&paths.out, unit))).collect();
    eprintln!(
        "ran      {} unit(s) in {:.1} min; {} sitting(s) left, {:.0} min by their stated lengths{}",
        units,
        clock.elapsed().as_secs_f64() / 60.0,
        left.len(),
        f64::from(left.iter().map(|sitting| sitting.seconds()).sum::<u32>()) / 60.0,
        left.first().map_or_else(String::new, |next| format!(
            "; the next, {}, about {:.1} min",
            manifest.tiers[next.tier].name,
            f64::from(next.seconds()) / 60.0
        ))
    );
    Ok(failures)
}

/// How many times, a second apart, a range waits for a quiet machine before a sitting: 20 minutes.
const QUIET_POLLS: u32 = 1_200;

/// Reads the one-minute load once a `pause` until it is under `bound` (M6 Z3, `run --sittings`), at most `polls`
/// times; returns the load it started at. A machine that reads no load isn't waited for; one that stays busy
/// stops the range, since a sitting started then would be void.
fn wait_for_quiet(
    bound: f32,
    mut read: impl FnMut() -> Option<f64>,
    pause: Duration,
    polls: u32,
) -> Result<Option<f64>, String> {
    let mut waited = 0;
    loop {
        let load = read();
        match load {
            Some(load) if load >= f64::from(bound) => {
                if waited == polls {
                    return Err(format!(
                        "the load stayed at {load:.1}, at or over {bound}, for {polls} checks a second apart: the \
                         range stops here; run it again from this sitting once the machine is quiet"
                    ));
                }
                if waited == 0 {
                    eprintln!("waiting  for the load, {load:.1}, to fall under {bound}");
                }
                waited += 1;
                std::thread::sleep(pause);
            }
            _ => {
                if waited > 0 {
                    eprintln!("quiet    after {waited} s");
                }
                return Ok(load);
            }
        }
    }
}

/// Whether a unit's status in `out` says it's complete.
fn done(out: &Path, unit: &Unit) -> bool {
    Status::read(out, &unit.name).is_some_and(|status| status.complete())
        && Status::checked_log(out, &unit.name).is_ok()
}

/// Count walks and timed host runs read the sandbox's log as data. A quiet
/// parent filter would hide the readings even when every frame was drawn.
pub(crate) fn bench_command(sandbox: &Path, content: &Path) -> Command {
    let mut command = Command::new(sandbox);
    command.env(CONTENT_DIR_ENV, content).env(FILTER_ENV, DEFAULT_FILTER);
    command
}

/// Runs one unit, a timed one with whether it opened its sitting and the load its start is held to; returns why it
/// failed, if it did.
fn run_unit(
    manifest: &ScaleBench,
    paths: &Paths,
    unit: &Unit,
    start: Option<(bool, f32)>,
    smoke: Option<Smoke>,
    stamp: &str,
) -> Result<Option<String>, String> {
    let counting = start.is_none();
    let tier = &manifest.tiers[unit.tier];
    let trace = paths.out.join(format!("{}.csv", unit.name));
    let replays = paths.replays.to_string_lossy();
    let args = manifest.args(unit, smoke, &replays, Some(&trace.to_string_lossy()));
    let tier_content = match tier.cook {
        Cook::Desktop => &paths.desktop,
        Cook::Mobile => &paths.mobile,
    };
    // A variant may mount another cook beside the tier's (D6's pair: the cells with one level, M5 Z2).
    let content = match unit.variant {
        Some(variant) => manifest.runs[unit.run].variants[variant].content_dir(tier_content),
        None => tier_content.clone(),
    };
    // A timed unit stops within its sitting's hold; one of counts alone gets room for a slow machine.
    let stated = u64::from(unit.seconds);
    let deadline = if counting {
        Duration::from_secs(stated * 2 + 300)
    } else {
        Duration::from_secs((stated * 2 + 60).min(u64::from(manifest.sitting_seconds)).max(stated + 30))
    };
    let mut command = bench_command(&paths.sandbox, &content);
    command.args(&args);
    let line = format!(
        "{stamp}{CONTENT_DIR_ENV}={} {} {}",
        content.display(),
        paths.sandbox.display(),
        args.join(" ")
    );
    run_named(&paths.out, &unit.name, unit.seconds, start, command, line, deadline)
}

/// Runs every unit that walks on the device called `device`, on the tiers `tiers` names (each its runs are on,
/// when empty), skipping complete ones (M5 Z2). Each goes through `launch`, a program and its leading
/// arguments, given `--` and the unit's sandbox arguments: it starts the sandbox on the device, already booted
/// with the bundle installed, prints the app's log as it runs and exits with its status
/// (`cargo xtask bench-scale launch`). Returns a line for each unit that failed, then for each verdict that
/// failed on the device.
pub fn run_on_device(
    manifest: &ScaleBench,
    out: &Path,
    device: &str,
    tiers: &[String],
    launch: &[String],
    smoke: Option<Smoke>,
) -> Result<Vec<String>, String> {
    let index = manifest.device(device).ok_or_else(|| {
        let names: Vec<&str> = manifest.devices.iter().map(|device| device.name.as_str()).collect();
        format!("the manifest lists no device {device:?}; it lists {}", names.join(", "))
    })?;
    let Some((program, leading)) = launch.split_first() else {
        return Err("a device's units need a launcher".into());
    };
    let units = manifest.on_device(index, tiers, smoke);
    if units.is_empty() {
        return Err(format!("no run walks on {device} on the tiers asked for"));
    }
    fs::create_dir_all(out).map_err(|e| format!("failed to create {}: {e}", out.display()))?;
    let mut failures = Vec::new();
    for unit in &units {
        if done(out, unit) {
            eprintln!("skipped  {} (complete; move its files to void/ to run it again)", unit.name);
            continue;
        }
        // No trace and no replays: a device's walk is counts alone, its frames and files on the device.
        let args = manifest.args(unit, smoke, "", None);
        let mut command = Command::new(program);
        command.args(leading).arg("--").args(&args);
        let line = format!("{} -- {}", launch.join(" "), args.join(" "));
        // A device draws slower than this Mac: its deadline is its own, never by this Mac's stated length.
        let deadline = manifest.device_deadline(unit, smoke);
        if let Some(failure) = run_named(out, &unit.name, unit.seconds, None, command, line, deadline)? {
            failures.push(failure);
        }
    }
    if smoke.is_some() {
        let mut text = String::new();
        report::smoke::report(
            &mut text,
            &mut failures,
            manifest,
            out,
            &units,
            &manifest.devices[index].preset,
        );
        eprint!("{text}");
        return Ok(failures);
    }
    let (lines, failed) = report::device_verdicts(manifest, out, index);
    for line in lines {
        eprintln!("{line}");
    }
    failures.extend(failed);
    Ok(failures)
}

/// Runs `command`, called `name` and stated at `seconds`, into `<out>/<name>.log` by `deadline` and writes its
/// status beside it (the phone session's steps too, M6 X3); returns why it failed, if it did. A timed unit's `start`
/// says whether it opened its sitting and the load its start is held to (M6 Z3): one over it runs, warned, and its
/// report voids it, so it can be moved to `void/` and run again.
pub(crate) fn run_named(
    out: &Path,
    name: &str,
    seconds: u32,
    start: Option<(bool, f32)>,
    mut command: Command,
    line: String,
    deadline: Duration,
) -> Result<Option<String>, String> {
    let log = out.join(format!("{name}.log"));
    let load = load();
    eprintln!(
        "running  {} ({} s stated, load {})",
        name,
        seconds,
        load.map_or_else(|| "unknown".to_owned(), |load| format!("{load:.1}"))
    );
    if let Some((opened, bound)) = start
        && let Some(load) = load.filter(|&load| load > f64::from(bound))
    {
        let which = if opened {
            "its sitting's first, held to the manifest's bound"
        } else {
            "held to its kind's limit"
        };
        eprintln!(
            "warning  {name} starts at a load of {load:.1}, over {bound} ({which}): its round will be void"
        );
    }
    let clock = Stopwatch::start();
    let exit = run_with_deadline(&mut command, &log, deadline)
        .map_err(|e| format!("failed to run the sandbox for {} ({}): {e}", name, log.display()))?;
    let status = Status {
        exit: exit.and_then(|exit| exit.code()),
        timed_out: exit.is_none(),
        seconds: clock.elapsed().as_secs_f64(),
        load,
        load_end: self::load(),
        opened: start.is_none_or(|(opened, _)| opened),
        command: line,
    };
    status.write_result(out, name).map_err(|e| format!("failed to write {}'s status: {e}", name))?;
    eprintln!(
        "{} {} in {:.0} s",
        if status.complete() { "done    " } else { "FAILED  " },
        name,
        status.seconds
    );
    Ok((!status.complete()).then(|| {
        format!(
            "{}: {}; its log is {}:\n{}",
            name,
            status.describe(),
            log.display(),
            crate::scenes::log_tail(&log)
        )
    }))
}

/// The machine's one-minute load: `sysctl` on macOS, `/proc/loadavg` on Linux, `None` where neither answers.
fn load() -> Option<f64> {
    if let Ok(text) = fs::read_to_string("/proc/loadavg") {
        return text.split_whitespace().next()?.parse().ok();
    }
    let output = Command::new("sysctl").args(["-n", "vm.loadavg"]).output().ok()?;
    // `{ 3.12 2.90 2.51 }`
    String::from_utf8_lossy(&output.stdout).split_whitespace().find_map(|word| word.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(out: PathBuf) -> Paths {
        fs::create_dir_all(&out).unwrap();
        let paths = Paths {
            sandbox: out.join("sandbox"),
            desktop: out.join("ci/desktop"),
            mobile: out.join("ci/mobile"),
            replays: out.join("replays"),
            out: out.join("logs"),
        };
        fs::create_dir_all(&paths.out).unwrap();
        fs::write(&paths.sandbox, "not executable").unwrap();
        for dir in [&paths.desktop, &paths.mobile, &paths.replays] {
            fs::create_dir_all(dir).unwrap();
        }
        paths
    }

    /// A range waits for the load to fall under the bound before a sitting's opening unit (M6 Z3), a check a
    /// pause apart, and stops where it never does.
    #[test]
    fn a_range_waits_for_a_quiet_machine_before_each_sitting() {
        let mut loads = [9.5, 8.0, 7.9].into_iter();
        let pause = Duration::from_millis(1);
        assert_eq!(wait_for_quiet(8.0, || loads.next(), pause, 10), Ok(Some(7.9)));
        assert_eq!(wait_for_quiet(8.0, || None, pause, 10), Ok(None), "no load read, no wait");
        let busy = wait_for_quiet(8.0, || Some(12.0), pause, 3).unwrap_err();
        assert!(busy.contains("stayed at 12.0") && busy.contains("3 checks"), "{busy}");
    }

    #[test]
    fn the_runner_skips_complete_units_and_the_plan_says_whats_left() {
        let manifest = ScaleBench::parse(
            &fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scale/fixtures/scale.ron"))
                .unwrap(),
        )
        .unwrap();
        let out = std::env::temp_dir().join(format!("sapphire_scale_skip_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).unwrap();
        let paths = paths(out.clone());
        let first = manifest.sittings(None).remove(0);
        let stamp = preparation::bind(&manifest, &paths, None).unwrap();
        let command = bench_command(&paths.sandbox, &paths.desktop);
        assert!(
            command
                .get_envs()
                .any(|(key, value)| key == FILTER_ENV && value == Some(DEFAULT_FILTER.as_ref()))
        );
        for unit in &first.units {
            let status = Status {
                exit: Some(0),
                timed_out: false,
                seconds: 1.0,
                load: Some(1.0),
                load_end: Some(1.0),
                opened: true,
                command: stamp.clone(),
            };
            fs::write(paths.out.join(format!("{}.log", unit.name)), "log").unwrap();
            status.write_result(&paths.out, &unit.name).unwrap();
        }
        // Every unit of sitting 1 is complete, so running it starts no sandbox (which isn't executable).
        assert_eq!(run(&manifest, &paths, Select::Sitting(1), None), Ok(Vec::new()));
        let text = plan(&manifest, None, Some(&paths));
        assert!(text.lines().next().unwrap().ends_with("done"), "{text}");
        // Each tier says the size and cook its units run at.
        assert!(text.contains("1280x590 mobile cook,"), "{text}");
        // Sitting 2 isn't, and its sandbox can't start: the run says so rather than skip it.
        assert!(run(&manifest, &paths, Select::Sitting(2), None).is_err());
        assert!(run(&manifest, &paths, Select::Sitting(99), None).unwrap_err().contains("no sitting 99"));
        // A range of complete sittings runs nothing, waiting for no load; a range past the plan is refused.
        assert_eq!(run(&manifest, &paths, Select::Sittings(1, 1), None), Ok(Vec::new()));
        assert!(
            run(&manifest, &paths, Select::Sittings(2, 99), None)
                .unwrap_err()
                .contains("no sittings 2 to 99")
        );
        let unit = &first.units[0];
        let log = paths.out.join(format!("{}.log", unit.name));
        let mut quiet = Status::read(&paths.out, &unit.name).unwrap();
        quiet.command = stamp.replace(DEFAULT_FILTER, "warn");
        quiet.write_result(&paths.out, &unit.name).unwrap();
        assert!(preparation::verify(&manifest, &paths.out, None).is_err(), "different log filter");
        assert!(done(&paths.out, unit), "the log itself is intact");
        fs::write(&log, "lo").unwrap();
        assert!(!done(&paths.out, unit), "truncated log");
        fs::remove_file(&log).unwrap();
        assert!(!done(&paths.out, unit), "missing log");
        fs::remove_dir_all(&out).unwrap();
    }

    #[test]
    fn a_batch_binds_the_preset_manifest_binary_replays_and_cooks() {
        let source = include_str!("scale/fixtures/scale.ron");
        let ci = ScaleBench::parse(source).unwrap();
        let budget = ScaleBench::parse(&source.replace("preset: \"ci\"", "preset: \"budget\"")).unwrap();
        let root = std::env::temp_dir().join(format!("sapphire_scale_bind_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut paths = paths(root.clone());
        assert!(preparation::bind(&budget, &paths, None).unwrap_err().contains("preset ci"));
        let smoke = Some(manifest::SMOKE);
        preparation::bind(&budget, &paths, smoke).unwrap();
        assert_eq!(preparation::verify(&budget, &paths.out, smoke).unwrap().as_deref(), Some("ci"));
        assert!(preparation::bind(&ci, &paths, None).is_err());
        paths.out = root.join("batch");
        fs::create_dir(&paths.out).unwrap();
        preparation::bind(&ci, &paths, None).unwrap();
        let changed = ScaleBench::parse(&source.replace("rounds: 2", "rounds: 3")).unwrap();
        assert!(preparation::bind(&changed, &paths, None).is_err());
        for dir in [&paths.replays, &paths.desktop, &paths.mobile] {
            let file = dir.join("input");
            fs::write(&file, "changed").unwrap();
            assert!(preparation::verify(&ci, &paths.out, None).is_err());
            fs::remove_file(file).unwrap();
        }
        fs::write(&paths.sandbox, "changed binary").unwrap();
        assert!(preparation::bind(&ci, &paths, None).is_err());

        paths.out = root.join("direct");
        fs::create_dir(&paths.out).unwrap();
        let content = root.join("budget/with-content");
        paths.desktop = content.join("desktop");
        paths.mobile = content.join("mobile");
        fs::create_dir_all(&paths.desktop).unwrap();
        fs::create_dir_all(&paths.mobile).unwrap();
        assert!(preparation::bind(&ci, &paths, None).is_err());
        preparation::bind(&budget, &paths, None).unwrap();
        assert_eq!(preparation::verify(&budget, &paths.out, None).unwrap().as_deref(), Some("budget"));
        fs::remove_dir_all(root).unwrap();
    }
}
