//! The phone session (M6 X3): every reading M6 owes a phone, taken in one run on a device, each beside what it
//! decides and which package or exit test it feeds (docs/m6-exit-run.md, "The phone session").
//!
//! - **The readings** are data, `bench/phone-session.ron` ([`PhoneSession`]), in the order the session takes
//!   them: B9's phone arms and X3's own (`bench/probes.ron`'s runs, one round each on the phone tiers), the
//!   long sittings in a window with the device read at their marks, a window read halfway through (Android's
//!   compositor for pre-rotation), and what no command can take (by hand) or no switch draws yet (waiting).
//! - **The device** is `cargo xtask phone-session`'s: it bundles and installs the release `dev` sandbox, boots a
//!   simulator or the emulator where no phone is named, puts the replays where the sandbox reads them, and hands
//!   this a tool, a program and its leading arguments: `<tool> launch -- <sandbox arguments>` runs the sandbox
//!   on the device and prints its log until it exits, with its status; `<tool> read <what>` prints one of the
//!   device's own readings ([`DeviceRead`]). So this names no platform's commands.
//! - **On a simulator or the emulator** (`Target::phone` false) every step that can run there runs, and every
//!   reading that needs a phone's sensor, power or GPU counters says "not read here: needs a device" in its place:
//!   the arms, the sittings (a minute each with `--quick`), the windows and the report are proved there, the
//!   figures are the simulator's and decide nothing.
//! - **The report** ([`report`]) is `report.md` beside every step's log and status and every device reading's
//!   file: each reading in the session's order, with its status, its figures where it has them, what it decides
//!   and what it feeds. A reading the session didn't reach is marked missing, never left out.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_time::Stopwatch;
use serde::Deserialize;

use crate::scale::log::{Entry, Log};
use crate::scale::manifest::{Cook, ScaleBench, Smoke, Unit};
use crate::scale::status::Status;

/// The session's readings, relative to the workspace root.
pub const SESSION: &str = "bench/phone-session.ron";

/// The arms' frames and size under `--quick`: the probes' smoke settings.
pub const QUICK: Smoke = crate::scale::manifest::SMOKE;

/// A sitting's length under `--quick`, in seconds, whatever its stated minutes.
const QUICK_SITTING_SECONDS: u32 = 60;

/// The session as written.
#[derive(Debug, Deserialize, TypePath)]
#[type_path = "sapphire::testkit"]
#[serde(deny_unknown_fields)]
pub struct PhoneSession {
    /// The readings, in the order the session takes them: the first sees the install's cold cache.
    pub readings: Vec<Reading>,
}

impl Versioned for PhoneSession {
    /// 1: M6 X3.
    const VERSION: u32 = 1;
}

/// One reading: what the session runs for it, and what it decides.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reading {
    /// Its files' stem: lowercase, digits and `-`.
    pub name: String,
    /// Its heading in the report.
    pub title: String,
    /// What its figures decide, by package, in the report's words.
    pub decides: String,
    /// The packages (docs/m6-plan.md's IDs) and exit tests (`exit test 5`) it feeds.
    pub feeds: Vec<String>,
    pub step: Step,
    /// What only a phone reads for it, beside what the step runs.
    #[serde(default)]
    pub needs: Vec<Need>,
    /// The one OS it is a question on, if it isn't both's.
    #[serde(default)]
    pub only_on: Option<Os>,
}

/// What the session runs for a reading.
#[derive(Clone, Debug, Deserialize)]
pub enum Step {
    /// `bench/probes.ron`'s runs by name, one round each on its phone tiers, every arm.
    Probes(Vec<String>),
    /// The windowed sandbox at the device's own tier for `minutes` (a minute with `--quick`), at the screen's
    /// fixed brightness, the device read at each of `marks` (minutes from its start) on a phone that can be.
    Sitting { args: Vec<String>, minutes: u32, marks: Vec<u32> },
    /// The windowed sandbox at the device's own tier for `seconds`, the device read by `read` halfway through.
    Window {
        args: Vec<String>,
        seconds: u32,
        #[serde(default)]
        read: Option<DeviceRead>,
    },
    /// No command takes it: how a person reads it on the day, with the session's arms running.
    ByHand(String),
    /// No switch draws it yet: which package adds the arm.
    Waiting(String),
}

/// What only a phone reads.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Need {
    /// The GPU's counters: the bytes a frame moves to and from memory.
    GpuCounters,
    /// The battery's draw.
    Power,
    /// The device's temperature and the OS's thermal state.
    Temperature,
}

impl Need {
    fn words(self) -> &'static str {
        match self {
            Self::GpuCounters => "the GPU's counters of the bytes a frame reads and writes in memory",
            Self::Power => "the battery's draw",
            Self::Temperature => "the device's temperature and thermal state",
        }
    }

    /// On a phone: how it's read, by this command (true) or by hand.
    fn on_a_phone(self, os: Os) -> (bool, &'static str) {
        match (self, os) {
            (Self::GpuCounters, Os::Ios) => (
                false,
                "Instruments' Metal System Trace (or Xcode's GPU frame capture's counters) on the device while each \
                 arm runs: the memory's read and write bytes a frame, arm against arm",
            ),
            (Self::GpuCounters, Os::Android) => (
                false,
                "the GPU's counters while each arm runs (AGI, Arm's Streamline on a Mali, Snapdragon Profiler on an \
                 Adreno): external read and write bytes a frame, arm against arm",
            ),
            (Self::Power, Os::Ios) => (
                false,
                "Instruments' Power Profiler on the device across the sitting, read at its marks (no command line \
                 reads an iPhone's draw)",
            ),
            (Self::Power, Os::Android) => (true, "`dumpsys battery` at each mark (`battery` files)"),
            (Self::Temperature, Os::Ios) => (true, "the app's own thermal state, in its `frame stats` lines"),
            (Self::Temperature, Os::Android) => {
                (true, "`dumpsys thermalservice` at each mark (`thermal` files) and the app's `frame stats`")
            }
        }
    }
}

/// A device's OS.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Os {
    Ios,
    Android,
}

impl Os {
    fn name(self) -> &'static str {
        match self {
            Self::Ios => "iOS",
            Self::Android => "Android",
        }
    }
}

/// A reading the device gives of itself, through the tool's `read`.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum DeviceRead {
    /// Android's compositor (`dumpsys SurfaceFlinger`): each layer's transform and composition.
    Surfaces,
    /// The battery (`dumpsys battery`): level, temperature, voltage and current.
    Battery,
    /// The OS's thermal state and sensors (`dumpsys thermalservice`).
    Thermal,
    /// The screen's brightness and whether it's automatic.
    Brightness,
}

impl DeviceRead {
    /// How the tool's `read` names it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Surfaces => "surfaces",
            Self::Battery => "battery",
            Self::Thermal => "thermal",
            Self::Brightness => "brightness",
        }
    }

    /// Whether a simulator's or an emulator's answer is a phone's: the compositor is the emulator's own, but a
    /// battery, a sensor or a screen there is a stand-in.
    fn simulated_means_anything(self) -> bool {
        matches!(self, Self::Surfaces)
    }
}

/// The device the session runs on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub os: Os,
    /// A phone, not the iOS Simulator or the Android emulator.
    pub phone: bool,
    /// What it's called in the units' names and the report: the platform's name (`ios`, `ios-sim`, `android`).
    pub name: String,
}

impl Target {
    /// Whether the session reads `read` here: a phone's own readings on Android only (an iPhone gives none to a
    /// command line), and on the emulator only what means anything there.
    fn reads(&self, read: DeviceRead) -> bool {
        self.os == Os::Android && (self.phone || read.simulated_means_anything())
    }
}

impl PhoneSession {
    /// The session in `text`, checked against `probes`, the probes' manifest its readings name runs of.
    pub fn parse(text: &str, probes: &ScaleBench) -> Result<Self, String> {
        let session: Self = sapphire_serialize::from_ron(text).map_err(|error| error.to_string())?;
        if session.readings.is_empty() {
            return Err("the session lists no reading".into());
        }
        let mut names = std::collections::BTreeSet::new();
        for reading in &session.readings {
            let name_ok = !reading.name.is_empty()
                && reading.name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            if !name_ok || !names.insert(reading.name.as_str()) {
                return Err(format!(
                    "reading {:?}: a name of its own, lowercase, digits and `-`",
                    reading.name
                ));
            }
            if reading.feeds.is_empty() || reading.decides.trim().is_empty() {
                return Err(format!("reading {:?} says what it decides and what it feeds", reading.name));
            }
            match &reading.step {
                Step::Probes(runs) if runs.is_empty() => {
                    return Err(format!("reading {:?} names no probe", reading.name));
                }
                Step::Probes(runs) => {
                    for run in runs {
                        let units = probes.one_round(run, Cook::Mobile, "check", None);
                        if units.as_ref().is_none_or(Vec::is_empty) {
                            return Err(format!(
                                "reading {:?}: no probe {run:?} runs on a phone tier in bench/probes.ron",
                                reading.name
                            ));
                        }
                    }
                }
                Step::Sitting { minutes, marks, .. } => {
                    if *minutes == 0 || marks.iter().any(|mark| *mark == 0 || mark > minutes) {
                        return Err(format!("reading {:?}: its marks fall inside its minutes", reading.name));
                    }
                }
                Step::Window { seconds: 0, .. } => {
                    return Err(format!("reading {:?}: a window of no seconds", reading.name));
                }
                Step::Window { .. } | Step::ByHand(_) | Step::Waiting(_) => {}
            }
        }
        Ok(session)
    }
}

/// What the session runs for one reading on `target`, in order: each a step's file stem and the sandbox's
/// arguments, or `None` for a reading that runs nothing there.
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    /// The probes' units, each with its arguments.
    pub units: Vec<(Unit, Vec<String>)>,
    /// A sitting's or a window's stem, its arguments and its length in seconds.
    pub window: Option<(String, Vec<String>, u32)>,
}

/// The steps of `reading` on `target`: its probes' units with their arguments (`replays` filled in), or its
/// window's. Nothing for a reading that isn't the target's OS's, or that runs nothing.
pub fn plan(reading: &Reading, probes: &ScaleBench, target: &Target, replays: &str, quick: bool) -> Planned {
    let mut planned = Planned { units: Vec::new(), window: None };
    if reading.only_on.is_some_and(|os| os != target.os) {
        return planned;
    }
    let smoke = quick.then_some(QUICK);
    match &reading.step {
        Step::Probes(runs) => {
            for run in runs {
                for unit in probes.one_round(run, Cook::Mobile, &target.name, smoke).unwrap_or_default() {
                    let args = probes.args(&unit, smoke, replays, None);
                    planned.units.push((unit, args));
                }
            }
        }
        Step::Sitting { args, minutes, .. } => {
            let seconds = if quick { QUICK_SITTING_SECONDS } else { minutes * 60 };
            planned.window =
                Some((window_stem(reading, target), window_args(args, target, replays, seconds), seconds));
        }
        Step::Window { args, seconds, .. } => {
            planned.window =
                Some((window_stem(reading, target), window_args(args, target, replays, *seconds), *seconds));
        }
        Step::ByHand(_) | Step::Waiting(_) => {}
    }
    planned
}

/// A window's arguments: its own with `{replays}` filled in, silent off a phone (a simulator plays through this
/// Mac's speakers), and ended by the clock.
fn window_args(args: &[String], target: &Target, replays: &str, seconds: u32) -> Vec<String> {
    let mut args: Vec<String> = args.iter().map(|arg| arg.replace("{replays}", replays)).collect();
    if !target.phone {
        args.push("--no-audio".to_owned());
    }
    args.extend(["--seconds".to_owned(), seconds.to_string()]);
    args
}

fn window_stem(reading: &Reading, target: &Target) -> String {
    format!("{}.window.{}", reading.name, target.name)
}

/// A device reading's file: `<reading>.<read>.<when>.txt`, `when` its mark in minutes or `mid`.
fn read_file(reading: &Reading, read: DeviceRead, when: &str) -> String {
    format!("{}.{}.{when}.txt", reading.name, read.name())
}

/// Runs the session on `target` through `tool` into `out`, reading by reading, skipping steps whose status says
/// they're complete, and writes `out/report.md`. Returns a line for each step that failed.
pub fn run(
    session: &PhoneSession,
    probes: &ScaleBench,
    target: &Target,
    tool: &[String],
    replays: &str,
    out: &Path,
    quick: bool,
) -> Result<Vec<String>, String> {
    let Some((program, leading)) = tool.split_first() else {
        return Err("the session needs a tool: a program and its leading arguments".into());
    };
    fs::create_dir_all(out).map_err(|e| format!("failed to create {}: {e}", out.display()))?;
    let launch = |args: &[String]| {
        let mut command = Command::new(program);
        command.args(leading).arg("launch").arg("--").args(args);
        let line = format!("{} launch -- {}", tool.join(" "), args.join(" "));
        (command, line)
    };
    let read = |reading: &Reading, what: DeviceRead, when: &str| {
        let file = out.join(read_file(reading, what, when));
        let output = Command::new(program).args(leading).args(["read", what.name()]).output();
        let text = match output {
            Ok(output) if output.status.success() => String::from_utf8_lossy(&output.stdout).into_owned(),
            Ok(output) => {
                format!("{FAILED_READ} ({}):\n{}", output.status, String::from_utf8_lossy(&output.stderr))
            }
            Err(error) => format!("{FAILED_READ}: it couldn't start: {error}"),
        };
        if let Err(error) = fs::write(&file, text) {
            eprintln!("failed to write {}: {error}", file.display());
        }
    };
    let mut failures = Vec::new();
    for (index, reading) in session.readings.iter().enumerate() {
        eprintln!("reading {} of {}: {}", index + 1, session.readings.len(), reading.title);
        let planned = plan(reading, probes, target, replays, quick);
        for (unit, args) in &planned.units {
            let rows = &probes.runs[unit.run].rows;
            if arm_ended(out, &unit.name, rows) == Ended::Complete {
                eprintln!("skipped  {} (complete)", unit.name);
                continue;
            }
            let (command, line) = launch(args);
            // A device draws slower than this Mac, and its stated length is this Mac's: four times it, and the
            // first compile beside, as `bench-scale device` allows.
            let deadline = Duration::from_secs(u64::from(unit.seconds) * 4 + 600);
            if let Some(failure) =
                crate::scale::run_named(out, &unit.name, unit.seconds, None, command, line, deadline)?
            {
                failures.push(failure);
            } else if let Ended::Failed(why) = arm_ended(out, &unit.name, rows) {
                // The launcher said 0; the log says otherwise (`simctl launch` exits 0 whatever the app did).
                failures.push(format!("{}: {why}", unit.name));
            }
        }
        let Some((stem, args, seconds)) = planned.window else { continue };
        if window_ended(out, &stem, seconds) == Ended::Complete {
            eprintln!("skipped  {stem} (complete)");
            continue;
        }
        // The device's readings while the window runs, each at its time from the launch (its load included).
        let mut reads: Vec<(Duration, DeviceRead, String)> = Vec::new();
        match &reading.step {
            Step::Sitting { minutes, marks, .. } => {
                for read in [DeviceRead::Brightness, DeviceRead::Battery, DeviceRead::Thermal] {
                    if target.reads(read) {
                        reads.push((Duration::ZERO, read, "start".to_owned()));
                    }
                }
                for mark in marks {
                    // A quick sitting's marks fall at the same shares of its minute.
                    let at = Duration::from_secs(u64::from(seconds) * u64::from(*mark) / u64::from(*minutes));
                    for read in [DeviceRead::Battery, DeviceRead::Thermal] {
                        if target.reads(read) {
                            reads.push((at, read, format!("{mark}m")));
                        }
                    }
                }
            }
            Step::Window { read: Some(read), .. } if target.reads(*read) => {
                reads.push((Duration::from_secs(u64::from(seconds) / 2), *read, "mid".to_owned()));
            }
            _ => {}
        }
        let (command, line) = launch(&args);
        let deadline = Duration::from_secs(u64::from(seconds) + 600);
        let window = std::thread::scope(|scope| {
            let window =
                scope.spawn(|| crate::scale::run_named(out, &stem, seconds, None, command, line, deadline));
            let start = Stopwatch::start();
            for (at, what, when) in &reads {
                // Bounded by the window's own deadline: a read never outwaits the window it reads.
                while start.elapsed() < *at && !window.is_finished() {
                    std::thread::sleep(Duration::from_millis(250));
                }
                if window.is_finished() {
                    // A mark the window didn't live to is marked, never dropped.
                    let file = out.join(read_file(reading, *what, when));
                    if let Err(error) =
                        fs::write(&file, format!("{SKIPPED}: the window ended before this mark\n"))
                    {
                        eprintln!("failed to write {}: {error}", file.display());
                    }
                    continue;
                }
                read(reading, *what, when);
            }
            window.join().map_err(|_| format!("{stem}'s runner panicked"))?
        })?;
        if window.is_none()
            && let Ended::Failed(why) = window_ended(out, &stem, seconds)
        {
            failures.push(format!("{stem}: {why}"));
        }
        failures.extend(window);
    }
    let report = report(session, probes, target, out, quick);
    let path = out.join("report.md");
    fs::write(&path, report).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    eprintln!("wrote {}", path.display());
    Ok(failures)
}

/// Where a reading stands, as the report's table gives it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// Every step ran on a phone, and what this command reads of the device it read.
    Read,
    /// Every step ran on a simulator or the emulator: the figures are its own and decide nothing.
    Ran,
    /// Nothing ran: it needs a phone.
    NeedsDevice,
    /// The steps ran on a phone, and part of it is a person's to read.
    ByHand,
    /// No switch draws it yet.
    Waiting,
    /// Not this OS's question.
    NotOnThisOs,
    /// A step failed: its log says why.
    Failed,
    /// A step the session didn't reach: no status beside its log.
    Missing,
}

impl Standing {
    fn words(&self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Ran => "ran here; its figures decide nothing",
            Self::NeedsDevice => "not read here: needs a device",
            Self::ByHand => "ran; part read by hand",
            Self::Waiting => "waiting on a switch",
            Self::NotOnThisOs => "not this OS's question",
            Self::Failed => "failed",
            Self::Missing => "missing: not run",
        }
    }
}

/// How a step ended, by its status and its log.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Ended {
    /// No status: never run.
    Missing,
    /// Why it failed.
    Failed(String),
    Complete,
}

impl Ended {
    /// A report's cell for it: `complete` for a complete one.
    fn words(&self, complete: impl FnOnce() -> String) -> String {
        match self {
            Self::Missing => "missing: not run".to_owned(),
            Self::Failed(why) => format!("failed: {why}"),
            Self::Complete => complete(),
        }
    }
}

/// How the arm `name`, reading `rows`, ended. Its launcher's exit isn't enough (`simctl launch` and `devicectl`
/// exit 0 whatever the app did): its log must hold the bench's result, `frames measured by phase` with frames
/// in its first phase, and each of its rows, read or logged as not exercised.
fn arm_ended(out: &Path, name: &str, rows: &[String]) -> Ended {
    let Some(status) = Status::read(out, name) else { return Ended::Missing };
    if !status.complete() {
        return Ended::Failed(status.describe());
    }
    let log = fs::read_to_string(out.join(format!("{name}.log"))).unwrap_or_default();
    arm_fault(&log, rows).map_or(Ended::Complete, Ended::Failed)
}

/// Why an arm's log shows it measured nothing, if it does.
fn arm_fault(log: &str, rows: &[String]) -> Option<String> {
    let first = log.lines().filter(|line| line.contains("frames measured by phase")).find_map(|line| {
        line.split_once("measured=[")?.1.split([',', ']']).next()?.trim().parse::<u64>().ok()
    });
    if !first.is_some_and(|frames| frames > 0) {
        return Some("its log has no bench result (no frames measured)".to_owned());
    }
    let parsed = Log::parse(log);
    let missing: Vec<&str> =
        rows.iter().filter(|row| cell(&parsed, row) == NOT_LOGGED).map(String::as_str).collect();
    (!missing.is_empty()).then(|| format!("its log has no {} row", missing.join(", ")))
}

/// How the window `stem`, stated at `seconds`, ended. It ends itself by `--seconds`, so it must have run that
/// long, logged the sandbox's `quit` and a `frame stats` line every two seconds of it, less one: a launcher's
/// exit and its time (the load's included) say nothing of whether it drew.
fn window_ended(out: &Path, stem: &str, seconds: u32) -> Ended {
    let Some(status) = Status::read(out, stem) else { return Ended::Missing };
    if !status.complete() {
        return Ended::Failed(status.describe());
    }
    if status.seconds < f64::from(seconds) {
        return Ended::Failed(format!(
            "ended after {:.0} s of a stated {seconds}, and its log says why",
            status.seconds
        ));
    }
    let log = fs::read_to_string(out.join(format!("{stem}.log"))).unwrap_or_default();
    if !log.lines().any(|line| line.contains(" quit presented=")) {
        return Ended::Failed("its log has no `quit`: the sandbox never ended by its clock".to_owned());
    }
    let lines = FrameStats::read(&log).windows;
    let least = (seconds / 2).saturating_sub(1);
    if lines < least {
        return Ended::Failed(format!(
            "its log has {lines} `frame stats` lines of the {least} its seconds need"
        ));
    }
    Ended::Complete
}

/// The device readings `reading` took, each file with what it holds: read, failed, or skipped.
fn device_reads(out: &Path, reading: &Reading) -> Vec<(String, Ended)> {
    let mut files: Vec<String> = fs::read_dir(out)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&format!("{}.", reading.name)) && name.ends_with(".txt"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|file| {
            let text = fs::read_to_string(out.join(&file)).unwrap_or_default();
            let ended = if text.starts_with(FAILED_READ) {
                Ended::Failed("the read failed".to_owned())
            } else if text.starts_with(SKIPPED) {
                Ended::Missing
            } else {
                Ended::Complete
            };
            (file, ended)
        })
        .collect()
}

/// The first words of a device reading's file whose read failed, and of one the window ended before.
const FAILED_READ: &str = "the read failed";
const SKIPPED: &str = "not read";

/// Where `reading` stands on `target` by what is in `out`.
pub fn standing(
    reading: &Reading,
    probes: &ScaleBench,
    target: &Target,
    out: &Path,
    quick: bool,
) -> Standing {
    if reading.only_on.is_some_and(|os| os != target.os) {
        return Standing::NotOnThisOs;
    }
    let planned = plan(reading, probes, target, "", quick);
    let mut ended: Vec<Ended> = planned
        .units
        .iter()
        .map(|(unit, _)| arm_ended(out, &unit.name, &probes.runs[unit.run].rows))
        .collect();
    ended.extend(planned.window.as_ref().map(|(stem, _, seconds)| window_ended(out, stem, *seconds)));
    // A device read that failed fails the reading; one the window ended before leaves it standing, and says so.
    ended.extend(
        device_reads(out, reading).into_iter().map(|(_, read)| read).filter(|read| *read != Ended::Missing),
    );
    if ended.iter().any(|ended| matches!(ended, Ended::Failed(_))) {
        return Standing::Failed;
    }
    if ended.contains(&Ended::Missing) {
        return Standing::Missing;
    }
    let by_hand = reading.needs.iter().any(|need| !need.on_a_phone(target.os).0);
    match (&reading.step, target.phone) {
        (Step::Waiting(_), _) => Standing::Waiting,
        (Step::ByHand(_), false) => Standing::NeedsDevice,
        (Step::ByHand(_), true) => Standing::ByHand,
        (_, false) => Standing::Ran,
        (_, true) if by_hand => Standing::ByHand,
        (_, true) => Standing::Read,
    }
}

/// The report: a table of every reading's standing, then each reading in the session's order with what it
/// decides, what it feeds, its steps' figures and files, and what only a phone reads for it.
pub fn report(
    session: &PhoneSession,
    probes: &ScaleBench,
    target: &Target,
    out: &Path,
    quick: bool,
) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "# The phone session on {}\n", target.name);
    let device = if target.phone {
        format!("**A phone ({}).** Every figure below is the device's own.", target.os.name())
    } else {
        format!(
            "**Not a phone:** the {}. Every step it can run ran, and proves the session runs end to end; its \
             figures are its own and decide nothing. Each reading that needs a phone's sensor, power or GPU \
             counters says so in its place.",
            match target.os {
                Os::Ios => "iOS Simulator",
                Os::Android => "Android emulator",
            }
        )
    };
    let _ = writeln!(text, "{device}");
    if quick {
        let _ = writeln!(
            text,
            "\n**Quick:** the arms at {} frames at {}, and each sitting {QUICK_SITTING_SECONDS} s, not its minutes.",
            QUICK.frames, QUICK.size
        );
    }
    let _ = writeln!(text, "\n| # | Reading | Feeds | Here |\n|---|---|---|---|");
    let standings: Vec<Standing> =
        session.readings.iter().map(|reading| standing(reading, probes, target, out, quick)).collect();
    for (index, (reading, standing)) in session.readings.iter().zip(&standings).enumerate() {
        let _ = writeln!(
            text,
            "| {} | {} | {} | {} |",
            index + 1,
            reading.title,
            reading.feeds.join(", "),
            standing.words()
        );
    }
    for (index, (reading, standing)) in session.readings.iter().zip(&standings).enumerate() {
        let _ = writeln!(text, "\n## {}. {}\n", index + 1, reading.title);
        let _ = writeln!(text, "**Here:** {}.\n", standing.words());
        let _ = writeln!(text, "**Decides:** {}\n", reading.decides);
        let _ = writeln!(text, "**Feeds:** {}.", reading.feeds.join(", "));
        if *standing == Standing::NotOnThisOs {
            let os = reading.only_on.map_or("", Os::name);
            let _ = writeln!(text, "\nA question on {os} alone: nothing runs on {}.", target.os.name());
            continue;
        }
        let planned = plan(reading, probes, target, "", quick);
        match &reading.step {
            Step::Probes(_) => arms(&mut text, probes, out, &planned.units),
            Step::Sitting { .. } | Step::Window { .. } => {
                if let Some((stem, _, seconds)) = &planned.window {
                    window(&mut text, reading, out, stem, *seconds);
                }
            }
            Step::ByHand(how) if target.phone => {
                let _ = writeln!(text, "\n**By hand:** {how}");
            }
            Step::ByHand(how) => {
                let _ = writeln!(text, "\n**Not read here: needs a device.** On the day: {how}");
            }
            Step::Waiting(why) => {
                let _ = writeln!(text, "\n**Waiting:** {why}");
            }
        }
        for need in &reading.needs {
            let (by_command, how) = need.on_a_phone(target.os);
            let line = match (target.phone, by_command) {
                (false, _) => {
                    format!("**Not read here: needs a device**, for {}. On a phone: {how}.", need.words())
                }
                (true, true) => format!("**Read by this command,** {}: {how}.", need.words()),
                (true, false) => format!("**By hand,** {}: {how}.", need.words()),
            };
            let _ = writeln!(text, "\n{line}");
        }
    }
    text
}

/// A probe step's arms: each unit's standing, its run's rows' medians and its log.
fn arms(text: &mut String, probes: &ScaleBench, out: &Path, units: &[(Unit, Vec<String>)]) {
    let mut run = None;
    for (unit, _) in units {
        let named = &probes.runs[unit.run];
        if run != Some(unit.run) {
            run = Some(unit.run);
            let _ = writeln!(text, "\n**`{}`**: {}.\n", named.name, named.about);
            let columns = columns(named);
            let _ = writeln!(text, "| Arm | Tier | Ran | {} | Log |", columns.join(" | "));
            let _ = writeln!(text, "|---|---|---|{}---|", "---|".repeat(columns.len()));
        }
        let arm = unit.variant.map_or("base", |index| named.variants[index].name.as_str());
        let tier = &probes.tiers[unit.tier].name;
        let seconds = Status::read(out, &unit.name).map_or(0.0, |status| status.seconds);
        let ran = arm_ended(out, &unit.name, &named.rows).words(|| format!("{seconds:.0} s"));
        let log = fs::read_to_string(out.join(format!("{}.log", unit.name))).map(|text| Log::parse(&text));
        let cells: Vec<String> = columns(named)
            .iter()
            .map(|column| log.as_ref().map_or_else(|_| "-".to_owned(), |log| cell(log, column)))
            .collect();
        let _ = writeln!(text, "| {arm} | {tier} | {ran} | {} | `{}.log` |", cells.join(" | "), unit.name);
    }
    if units.is_empty() {
        let _ = writeln!(text, "\nNo arm runs on this device's tiers.");
    }
}

/// A probe's columns: its rows, then what its reads add: a load's time and the pipelines its frames built
/// (`Pipelines`), and the process's and the memoryless attachments' most (`Memory`).
fn columns(run: &crate::scale::manifest::Run) -> Vec<String> {
    use crate::scale::manifest::Read;
    let mut columns = run.rows.clone();
    if run.read.contains(&Read::Pipelines) {
        columns.extend([LOAD.to_owned(), BUILT_IN_PLAY.to_owned()]);
    }
    if run.read.contains(&Read::Memory) {
        columns.extend([PROCESS.to_owned(), MEMORYLESS.to_owned()]);
    }
    columns
}

const LOAD: &str = "load";
const BUILT_IN_PLAY: &str = "pipelines built in play";
const PROCESS: &str = "process, most";
const MEMORYLESS: &str = "memoryless, most";

/// A column's cell from a unit's log.
fn cell(log: &Log, column: &str) -> String {
    let most = |field: &str| {
        log.memory
            .values()
            .filter_map(|memory| memory.fields.get(field).map(|[_, most, _]| *most))
            .reduce(f64::max)
            .map_or_else(|| "not logged".to_owned(), |most| format!("{most:.1} MiB"))
    };
    match column {
        LOAD => log.startup_ms.map_or_else(|| "not logged".to_owned(), |ms| format!("{ms:.0} ms")),
        BUILT_IN_PLAY if log.pipelines.is_empty() => "not logged".to_owned(),
        BUILT_IN_PLAY => {
            log.pipelines.values().map(|pipelines| pipelines.first_use).max().unwrap_or(0).to_string()
        }
        PROCESS => most("process_mib"),
        MEMORYLESS => most("memoryless_mib"),
        row => median(log, row),
    }
}

/// A row's median from whichever phase logged it, GPU rows from the GPU phase: ms for a time, a count's p50, p95
/// and total over the phase (a count that moves on a few frames reads 0 at p50), or what the log says of it.
fn median(log: &Log, row: &str) -> String {
    for phase in ["gpu", "cpu", "drawn", "first"] {
        match log.timed(phase, row) {
            Some(Entry::Read(timed)) => return format!("{:.3} ms", timed.p50 / 1000.0),
            Some(Entry::NotExercised) => return "not exercised".to_owned(),
            None => {}
        }
        match log.counted(phase, row) {
            Some(Entry::Read(counted)) => {
                let total = counted.total.map_or_else(|| "-".to_owned(), |total| total.to_string());
                return format!("{} / {} / {total}", counted.p50, counted.p95);
            }
            Some(Entry::NotExercised) => return "not exercised".to_owned(),
            None => {}
        }
    }
    if let Some(value) = log.fields.get(row) {
        return format!("{value}");
    }
    NOT_LOGGED.to_owned()
}

const NOT_LOGGED: &str = "not logged";

/// A window's standing and what its `frame stats` lines say, then the device's readings beside it.
fn window(text: &mut String, reading: &Reading, out: &Path, stem: &str, seconds: u32) {
    let ran = Status::read(out, stem).map_or(0.0, |status| status.seconds);
    let status = window_ended(out, stem, seconds).words(|| format!("ran {ran:.0} s of a stated {seconds}"));
    let _ = writeln!(text, "\n**Window** (`{stem}.log`): {status}.");
    if let Ok(log) = fs::read_to_string(out.join(format!("{stem}.log"))) {
        let stats = FrameStats::read(&log);
        let _ = writeln!(text, "\n{}", stats.describe());
    }
    let reads = device_reads(out, reading);
    if !reads.is_empty() {
        let list: Vec<String> = reads
            .iter()
            .map(|(file, read)| match read {
                Ended::Complete => format!("`{file}`"),
                Ended::Failed(_) => format!("`{file}` (failed: the file says why)"),
                Ended::Missing => format!("`{file}` (not read: the window ended before its mark)"),
            })
            .collect();
        let _ = writeln!(
            text,
            "\n**The device's readings,** each at its time from the launch, the load included: {}.",
            list.join(", ")
        );
    }
}

/// What a window's `frame stats` lines say over its run: the rate, the heat, the hint session's threads and the
/// interpolation fraction's walk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameStats {
    /// Lines read.
    pub windows: u32,
    pub fps: Vec<f64>,
    /// Each distinct thermal reading in the order first seen.
    pub thermal: Vec<String>,
    /// The hint session's threads, where one ran.
    pub hint_threads: Option<String>,
    pub alpha_drift: Vec<f64>,
    pub alpha_mean: Vec<f64>,
}

impl FrameStats {
    pub fn read(log: &str) -> Self {
        let mut stats = Self::default();
        for line in log.lines().filter(|line| line.contains(" frame stats ")) {
            let fields = crate::scale::log::fields(line);
            let field = |name: &str| fields.iter().find(|(key, _)| *key == name).map(|(_, value)| *value);
            let float = |name: &str| field(name).and_then(|value| value.parse::<f64>().ok());
            stats.windows += 1;
            stats.fps.extend(float("fps"));
            stats.alpha_drift.extend(float("alpha_drift"));
            stats.alpha_mean.extend(float("alpha_mean"));
            if let Some(thermal) = spaced_field(line, "thermal")
                && !stats.thermal.iter().any(|seen| seen == thermal)
            {
                stats.thermal.push(thermal.to_owned());
            }
            if let Some(threads) = field("hint_threads") {
                stats.hint_threads = Some(threads.to_owned());
            }
        }
        stats
    }

    fn describe(&self) -> String {
        if self.windows == 0 {
            return "Its log has no `frame stats` line.".to_owned();
        }
        let spread = |values: &[f64]| {
            let least = values.iter().copied().fold(f64::INFINITY, f64::min);
            let most = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            if values.is_empty() { "-".to_owned() } else { format!("{least:.3} to {most:.3}") }
        };
        format!(
            "`frame stats`, {} lines: fps {}; thermal {}; the hint session's threads {}; the interpolation \
             fraction's mean {} and its walk a frame {}.",
            self.windows,
            spread(&self.fps),
            if self.thermal.is_empty() { "not logged".to_owned() } else { self.thermal.join(", then ") },
            self.hint_threads.as_deref().unwrap_or("none (no hint session)"),
            spread(&self.alpha_mean),
            spread(&self.alpha_drift),
        )
    }
}

/// A field whose value is written unquoted with spaces in it (`thermal=Fair, headroom 0.71, hint session live`):
/// up to the next ` <name>=`.
fn spaced_field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let start = line.find(&format!(" {name}="))? + name.len() + 2;
    let rest = &line[start..];
    let next = rest.match_indices(' ').map(|(at, _)| at).find(|&at| {
        let word = rest[at + 1..].split(' ').next().unwrap_or_default();
        word.split_once('=').is_some_and(|(key, _)| {
            !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        })
    });
    Some(&rest[..next.unwrap_or(rest.len())])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probes() -> ScaleBench {
        ScaleBench::parse(include_str!("../../../bench/probes.ron")).unwrap()
    }

    fn session() -> PhoneSession {
        PhoneSession::parse(include_str!("../../../bench/phone-session.ron"), &probes()).unwrap()
    }

    fn simulator() -> Target {
        Target { os: Os::Ios, phone: false, name: "ios-sim".to_owned() }
    }

    /// The shipped session holds every reading X3's row names, in its order, then the nature zone's (M6 Z1).
    #[test]
    fn the_session_takes_the_rows_readings_in_order() {
        let session = session();
        let names: Vec<&str> = session.readings.iter().map(|reading| reading.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "warm-up",
                "vertex-or-pixel",
                "tour-sitting",
                "fight-sitting",
                "external-bytes",
                "colour-target",
                "pre-rotation",
                "astc-allocation",
                "cpu-tails",
                "hint-session",
                "interpolation-fraction",
                "lazy-memory",
                "character-prepass",
                "nature-zone",
            ]
        );
        // The cold cache is the install's, so the warm-up reads first.
        assert!(matches!(&session.readings[0].step, Step::Probes(runs) if runs == &["phone-warm-up"]));
        let runs = |name: &str| match &session.readings.iter().find(|r| r.name == name).unwrap().step {
            Step::Probes(runs) => runs.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(runs("cpu-tails"), ["fight-pool", "worker-class-phones", "encoder-cap-phones"]);
        assert!(runs("vertex-or-pixel").contains(&"pk-lods".to_owned()));
        assert!(runs("character-prepass").contains(&"character-prepass-phones".to_owned()));
        let pre_rotation = session.readings.iter().find(|r| r.name == "pre-rotation").unwrap();
        assert_eq!(pre_rotation.only_on, Some(Os::Android));
        assert!(matches!(pre_rotation.step, Step::Window { read: Some(DeviceRead::Surfaces), .. }));
        // The nature zone's reading is the batch's every-feature walk, by its arguments and frames.
        assert_eq!(runs("nature-zone"), ["phone-nature"]);
        let batch = ScaleBench::parse(include_str!("../../../bench/scale.ron")).unwrap();
        let (walk, probes) = (batch.run("nature-all").unwrap(), probes());
        let phone = probes.run("phone-nature").unwrap();
        assert_eq!((&phone.args, phone.frames), (&walk.args, walk.frames));
    }

    /// A session naming a probe the manifest lacks, or none on a phone tier, is refused; so is a mark past its
    /// sitting's end.
    #[test]
    fn a_session_names_probes_that_run_on_a_phone() {
        let probes = probes();
        let text = include_str!("../../../bench/phone-session.ron");
        let unknown = text.replacen("\"pk-lods\"", "\"pk-lodz\"", 1);
        assert!(PhoneSession::parse(&unknown, &probes).unwrap_err().contains("pk-lodz"));
        let desktop = text.replacen("\"pk-lods\"", "\"main-depth-fight\"", 1);
        assert!(PhoneSession::parse(&desktop, &probes).unwrap_err().contains("main-depth-fight"));
        let late = text.replacen("marks: [15, 30]", "marks: [15, 31]", 1);
        assert!(PhoneSession::parse(&late, &probes).unwrap_err().contains("marks"));
    }

    /// A reading that decides by a time runs an arm that reads one (M6 Z3): the nature zone's, against 13 and 26 ms of
    /// GPU frame, once ran one phase, the cold one, and printed none.
    #[test]
    fn a_reading_that_decides_by_a_time_has_a_timed_row() {
        let (session, probes) = (session(), probes());
        for reading in &session.readings {
            let Step::Probes(names) = &reading.step else { continue };
            let timed = names.iter().any(|name| {
                let run = probes.run(name).unwrap();
                run.phases == 3
                    && run.rows.iter().any(|row| row.starts_with("gpu ") || row.starts_with("cpu "))
            });
            let by_time = [" ms", "time", "frame"].iter().any(|word| reading.decides.contains(word));
            // The load is the cold warm-up's time, from the process's start.
            let by_load = names.iter().any(|name| {
                probes.run(name).unwrap().read.contains(&crate::scale::manifest::Read::Pipelines)
            });
            assert!(!by_time || timed || by_load && !reading.decides.contains(" ms"), "{}", reading.name);
        }
        // The memory line is a measured walk's, which the cold phase alone isn't.
        assert_eq!(probes.run("phone-memory").unwrap().phases, 3);
    }

    /// The arms run one round on the phone tiers alone, every variant, named for the device, with no trace and
    /// the device's replays; a sitting runs its minutes, or a minute when quick, ended by the clock.
    #[test]
    fn the_plan_runs_each_arm_once_on_the_phone_tiers() {
        let (session, probes, target) = (session(), probes(), simulator());
        let tails = session.readings.iter().find(|r| r.name == "cpu-tails").unwrap();
        let planned = plan(tails, &probes, &target, "/device/replays", false);
        // fight-pool: 3 arms, worker-class-phones: 4, encoder-cap-phones: 2, each on two tiers.
        assert_eq!(planned.units.len(), 18);
        let (unit, args) = &planned.units[0];
        assert_eq!(unit.name, "fight-pool.mobile-high.one.ios-sim.r1");
        assert!(args.iter().any(|arg| arg == "/device/replays/district-encounter.sreplay"), "{args:?}");
        assert!(!args.iter().any(|arg| arg == "--bench-trace"), "a device writes no trace: {args:?}");
        assert!(planned.units.iter().all(|(unit, _)| !probes.tiers[unit.tier].name.starts_with("desktop")));
        let quick = plan(tails, &probes, &target, "/r", true);
        assert!(quick.units.iter().all(|(_, args)| args.windows(2).any(|pair| pair == ["--bench", "200"])));
        let tour = session.readings.iter().find(|r| r.name == "tour-sitting").unwrap();
        let (stem, args, seconds) = plan(tour, &probes, &target, "/r", false).window.unwrap();
        assert_eq!((stem.as_str(), seconds), ("tour-sitting.window.ios-sim", 1800));
        assert!(args.ends_with(&["--seconds".to_owned(), "1800".to_owned()]), "{args:?}");
        assert!(args.iter().any(|arg| arg == "--no-audio"), "a sitting is silent: {args:?}");
        assert_eq!(plan(tour, &probes, &target, "/r", true).window.unwrap().2, 60);
        let pre_rotation = session.readings.iter().find(|r| r.name == "pre-rotation").unwrap();
        assert_eq!(
            plan(pre_rotation, &probes, &target, "/r", false),
            Planned { units: Vec::new(), window: None }
        );
    }

    /// The report on fixture logs: every reading in the session's order, a step that never ran marked missing
    /// (not dropped), a failed one failed, an arm or a window whose launcher exited 0 judged by its log, a
    /// device-only reading marked on a simulator, and the arms' rows read from their logs.
    #[test]
    fn the_report_keeps_every_reading_and_marks_what_is_missing() {
        let (session, probes, target) = (session(), probes(), simulator());
        let out = std::env::temp_dir().join(format!("sapphire_phone_report_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/phone/fixtures");
        let ran = |stem: &str, exit: i32, seconds: f64| {
            let status = Status {
                exit: Some(exit),
                timed_out: false,
                seconds,
                load: None,
                load_end: None,
                opened: true,
                command: String::new(),
            };
            status.write(&out, stem).unwrap();
        };
        let done = |stem: &str, exit: i32| ran(stem, exit, 12.0);
        // The warm-up ran, with its log; the vertex-or-pixel arms ran, the half ones exiting 1. The tour's
        // window ran its minute; the fight's exited 0 after a second, its app having refused its arguments, and
        // the fraction's exited 0 after its minute with no `frame stats` line.
        done("phone-warm-up.mobile-high.ios-sim.r1", 0);
        fs::copy(fixtures.join("warm-up.log"), out.join("phone-warm-up.mobile-high.ios-sim.r1.log")).unwrap();
        let vertex = session.readings.iter().find(|r| r.name == "vertex-or-pixel").unwrap();
        for (unit, _) in plan(vertex, &probes, &target, "", true).units {
            done(&unit.name, i32::from(unit.name.contains(".half.")));
            fs::copy(fixtures.join("arm.log"), out.join(format!("{}.log", unit.name))).unwrap();
        }
        let window = fs::read_to_string(fixtures.join("window.log")).unwrap();
        let first = window.lines().next().unwrap();
        let minute = format!("{}{window}", format!("{first}\n").repeat(26));
        ran("tour-sitting.window.ios-sim", 0, 61.0);
        fs::write(out.join("tour-sitting.window.ios-sim.log"), &minute).unwrap();
        ran("fight-sitting.window.ios-sim", 0, 1.3);
        ran("interpolation-fraction.window.ios-sim", 0, 61.0);
        let quit = window.lines().last().unwrap();
        fs::write(out.join("interpolation-fraction.window.ios-sim.log"), format!("{quit}\n")).unwrap();

        let text = report(&session, &probes, &target, &out, true);
        let headings: Vec<&str> = text.lines().filter(|line| line.starts_with("## ")).collect();
        assert_eq!(headings.len(), session.readings.len(), "{text}");
        for (index, (heading, reading)) in headings.iter().zip(&session.readings).enumerate() {
            assert_eq!(*heading, format!("## {}. {}", index + 1, reading.title));
        }
        let row = |name: &str| {
            let title = &session.readings.iter().find(|r| r.name == name).unwrap().title;
            text.lines()
                .find(|line| line.starts_with("| ") && line.contains(title.as_str()))
                .unwrap()
                .to_owned()
        };
        assert!(row("warm-up").ends_with("| ran here; its figures decide nothing |"), "{}", row("warm-up"));
        assert!(row("vertex-or-pixel").ends_with("| failed |"));
        assert!(row("tour-sitting").ends_with("| ran here; its figures decide nothing |"));
        assert!(row("fight-sitting").ends_with("| failed |"), "{}", row("fight-sitting"));
        assert!(text.contains("failed: ended after 1 s of a stated 60, and its log says why"), "{text}");
        assert!(row("interpolation-fraction").ends_with("| failed |"));
        assert!(
            text.contains("failed: its log has 0 `frame stats` lines of the 29 its seconds need"),
            "{text}"
        );
        assert!(row("lazy-memory").ends_with("| missing: not run |"));
        assert!(row("cpu-tails").ends_with("| missing: not run |"));
        assert!(row("astc-allocation").ends_with("| not read here: needs a device |"));
        assert!(row("colour-target").ends_with("| waiting on a switch |"));
        assert!(row("pre-rotation").ends_with("| not this OS's question |"));
        // The arms' rows from their logs, and an arm never run in a row of its own.
        assert!(text.contains("| tier | mobile-high | 12 s | 4.200 ms |"), "{text}");
        // A count reads its p50, p95 and total: a level moved on a few frames reads 0 at p50.
        assert!(text.contains("| 166692 / 166692 / 33338400 | 0 / 1 / 50 |"), "{text}");
        assert!(
            text.contains("| fight-pool.mobile-high.one.ios-sim.r1 |") || text.contains("missing: not run |")
        );
        assert!(text.contains("`fight-pool.mobile-high.one.ios-sim.r1.log`"), "an arm never run is listed");
        // The window's frame stats, and a device-only need marked.
        assert!(text.contains("thermal Nominal, hint session live, then Fair"), "{text}");
        assert!(text.contains("walk a frame 0.000 to 0.012"), "{text}");
        assert!(text.contains("**Not read here: needs a device**, for the battery's draw."), "{text}");
        fs::remove_dir_all(&out).unwrap();
    }

    /// A launcher's exit 0 says nothing of the app on iOS (`simctl launch`, `devicectl`): an arm stands complete
    /// only with a bench result and every one of its rows in its log, a window only with its `quit` and its
    /// `frame stats` lines, and a device read that failed fails its reading.
    #[test]
    fn an_arm_or_window_that_exited_0_is_judged_by_its_log() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/phone/fixtures");
        let arm = fs::read_to_string(fixtures.join("arm.log")).unwrap();
        let rows = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>();
        assert_eq!(arm_fault(&arm, &rows(&["gpu frame", "gpu prepasses", "main triangles"])), None);
        assert_eq!(
            arm_fault(&arm, &rows(&["gpu frame", "gpu upscale"])),
            Some("its log has no gpu upscale row".to_owned()),
            "a row neither read nor logged as not exercised"
        );
        let unmeasured: String = arm
            .lines()
            .filter(|line| !line.contains("frames measured"))
            .map(|line| format!("{line}\n"))
            .collect();
        assert_eq!(
            arm_fault(&unmeasured, &[]),
            Some("its log has no bench result (no frames measured)".to_owned())
        );
        let none = arm.replace("measured=[200, 200, 200]", "measured=[0, 0, 0]");
        assert!(arm_fault(&none, &[]).is_some(), "a bench that measured no frame");

        let out = std::env::temp_dir().join(format!("sapphire_phone_judged_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out);
        fs::create_dir_all(&out).unwrap();
        let status = |stem: &str, seconds: f64| {
            let status = Status {
                exit: Some(0),
                timed_out: false,
                seconds,
                load: None,
                load_end: None,
                opened: true,
                command: String::new(),
            };
            status.write(&out, stem).unwrap();
        };
        // `simctl launch` exited 0 for an app that refused its arguments: failed, by its log.
        status("arm", 12.0);
        fs::write(out.join("arm.log"), "INFO sapphire::platform: app initialization failed: no\n").unwrap();
        assert_eq!(
            arm_ended(&out, "arm", &[]),
            Ended::Failed("its log has no bench result (no frames measured)".to_owned())
        );
        assert_eq!(arm_ended(&out, "never", &[]), Ended::Missing);

        let window = fs::read_to_string(fixtures.join("window.log")).unwrap();
        status("window", 9.0);
        fs::write(out.join("window.log"), &window).unwrap();
        assert_eq!(window_ended(&out, "window", 8), Ended::Complete, "three lines of the three 8 s need");
        assert!(
            matches!(window_ended(&out, "window", 10), Ended::Failed(why) if why.contains("ended after 9 s"))
        );
        status("window", 61.0);
        assert!(
            matches!(window_ended(&out, "window", 60), Ended::Failed(why) if why.contains("3 `frame stats` lines"))
        );
        let unquit: String =
            window.lines().filter(|line| !line.contains("quit")).map(|line| format!("{line}\n")).collect();
        fs::write(out.join("window.log"), unquit).unwrap();
        status("window", 9.0);
        assert!(matches!(window_ended(&out, "window", 8), Ended::Failed(why) if why.contains("no `quit`")));

        // A device read: read, failed, or not reached before the window ended.
        let session = session();
        let pre_rotation = session.readings.iter().find(|r| r.name == "pre-rotation").unwrap();
        fs::write(out.join("pre-rotation.surfaces.mid.txt"), "Display 0\n").unwrap();
        let skipped = format!("{SKIPPED}: the window ended before this mark\n");
        fs::write(out.join("pre-rotation.battery.15m.txt"), skipped).unwrap();
        assert_eq!(
            device_reads(&out, pre_rotation),
            [
                ("pre-rotation.battery.15m.txt".to_owned(), Ended::Missing),
                ("pre-rotation.surfaces.mid.txt".to_owned(), Ended::Complete)
            ]
        );
        fs::write(out.join("pre-rotation.surfaces.mid.txt"), format!("{FAILED_READ} (exit status: 1):\n"))
            .unwrap();
        assert!(matches!(&device_reads(&out, pre_rotation)[1].1, Ended::Failed(_)));
        fs::remove_dir_all(&out).unwrap();
    }

    /// On a phone, what the command reads is read and the rest is by hand; Android reads its battery and heat
    /// at a sitting's marks, an iPhone none, the emulator only its compositor.
    #[test]
    fn a_phone_reads_what_a_simulator_cant() {
        let android = Target { os: Os::Android, phone: true, name: "android".to_owned() };
        let emulator = Target { phone: false, ..android.clone() };
        let iphone = Target { os: Os::Ios, phone: true, name: "ios".to_owned() };
        assert!(android.reads(DeviceRead::Battery) && android.reads(DeviceRead::Surfaces));
        assert!(!emulator.reads(DeviceRead::Battery) && emulator.reads(DeviceRead::Surfaces));
        assert!(!iphone.reads(DeviceRead::Thermal) && !iphone.reads(DeviceRead::Surfaces));
        assert!(Need::Power.on_a_phone(Os::Android).0 && !Need::Power.on_a_phone(Os::Ios).0);
        assert!(!Need::GpuCounters.on_a_phone(Os::Android).0);
    }

    #[test]
    fn frame_stats_read_the_rate_the_heat_and_the_fraction() {
        let stats = FrameStats::read(include_str!("phone/fixtures/window.log"));
        assert_eq!(stats.windows, 3);
        assert_eq!(stats.fps, [59.9, 60.0, 58.4]);
        assert_eq!(stats.thermal, ["Nominal, hint session live", "Fair, headroom 0.71, hint session live"]);
        assert_eq!(spaced_field("a thermal=Nominal", "thermal"), Some("Nominal"));
        assert_eq!(stats.hint_threads.as_deref(), Some("Some(4)"));
        assert_eq!(stats.alpha_drift, [0.0, 0.0, 0.012]);
        assert_eq!(FrameStats::read("no such line").windows, 0);
    }
}
