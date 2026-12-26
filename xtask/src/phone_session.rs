//! `cargo xtask phone-session --platform ios|ios-sim|android [--device <id>] [--out <dir>] [--quick]` (M6 X3):
//! every reading M6 owes a phone, in one command, on the day one is connected (docs/m6-exit-run.md, "The phone
//! session").
//!
//! It puts the mobile cook and the `ci` district together (as `bench-scale device` does), bundles the release
//! `dev` sandbox with them, installs it fresh on the device (uninstalled first, so the first reading sees a cold
//! pipeline cache), copies the committed replays into the app's own folder there, and has the testkit take
//! `bench/phone-session.ron`'s readings in order (`sapphire_testkit phone run`), each through this command's
//! `tool`: `phone-session tool … launch -- <sandbox arguments>` runs the sandbox on the device and prints its log
//! until it exits, `phone-session tool … read <what>` prints one of the device's own readings (Android's
//! compositor, battery, heat and screen). The report, every step's log and status and every reading's file go to
//! `target/phone-session/<commit>/<platform>[-quick]/` unless `--out` names a folder; a step whose status says it
//! is complete is skipped, so a session cut short goes on where it stopped.
//!
//! - **The device:** `--device` names a phone already connected (`--platform ios`, a UDID from
//!   `xcrun devicectl list devices`, signed with `--identity` and `--profile`; `--platform android`, a serial from
//!   `adb devices`). Without it, `ios-sim` boots a private simulator and `android` the headless emulator, each
//!   deleted or stopped at the end, and the report says the figures are theirs: every step that runs there runs,
//!   and every reading that needs a phone's sensors, power or GPU counters says "not read here: needs a device".
//!   An Android serial that is the emulator counts as the emulator.
//! - **Silent off a phone:** the arms are benches, which open no audio device (the sandbox fails one that did),
//!   the windows take `--no-audio` there, and the emulator runs with `-no-audio`.
//! - **`--quick`** runs the arms at 200 frames at 320x180 and each thirty-minute sitting for a minute: the
//!   session proved end to end in under an hour, its figures nobody's.
//!
//! - **Android's log:** a bench logs its result in one burst as it ends, which logd's default buffer (256 KiB on
//!   the emulator) can drop before `adb logcat` reads it. The session sets the main buffer to 16
//!   MiB (`logcat -G`, [`platforms::widen_log`]) at its start and again before each launch, and puts
//!   back the size it found at its end: the device is someone's phone, and a larger buffer holds memory in logd
//!   until a reboot. A session cut short leaves the larger buffer, which costs nothing but that memory.
//!
//! Run it inside the device slot (`slot --device`): one simulator or emulator up on the machine at once.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};

use crate::bench::{CellLevels, Preset};
use crate::bench_scale;
use crate::cli::Args;
use crate::content::Cook;
use crate::platforms::{self, App, Platform};
use crate::workspace;

/// The readings, relative to the workspace root.
const SESSION: &str = "bench/phone-session.ron";

/// The benchmark preset whose district the bundle carries: a phone's bundle holds the district whole, so the
/// `budget` one's gigabytes don't go on a device (as `bench/scale.ron`'s devices).
const PRESET: Preset = Preset::Ci;

/// Where the committed replays go on the device, in the app's own folder.
const REPLAYS: &str = "phone-session-replays";

struct SessionOptions {
    platform: Platform,
    device: Option<String>,
    out: Option<PathBuf>,
    quick: bool,
    dry_run: bool,
    options: platforms::Options,
}

fn parse(mut args: Args, folder: &Path) -> anyhow::Result<SessionOptions> {
    let platform = args.required::<Platform>("--platform")?;
    let device = args.value::<String>("--device")?;
    let out = args.value::<PathBuf>("--out")?;
    let quick = args.flag("--quick");
    let dry_run = args.flag("--dry-run");
    let identity = args.value::<String>("--identity")?;
    let profile = args.value::<PathBuf>("--profile")?;
    args.finish(false)?;
    ensure!(
        matches!(platform, Platform::Ios | Platform::IosSim | Platform::Android),
        "the phone session runs on `--platform ios`, `ios-sim` or `android`, not `{platform}`"
    );
    ensure!(
        platform != Platform::Ios || device.is_some(),
        "`--platform ios` is a phone: name it with --device (`xcrun devicectl list devices`)"
    );
    ensure!(
        platform != Platform::IosSim || device.is_none(),
        "the session boots a private simulator of its own: drop --device"
    );

    ensure!(device.as_deref().is_none_or(|id| !id.trim().is_empty()), "--device needs an identifier");
    let options = platforms::Options {
        release: true,
        features: vec!["dev".to_owned()],
        content: Some(bench_scale::content_folder(folder, PRESET, Cook::Mobile, CellLevels::On)),
        identity,
        profile,
        ..platforms::Options::default()
    };
    platforms::check_session_options(platform, &options)?;
    Ok(SessionOptions { platform, device, out, quick, dry_run, options })
}

pub fn run(mut args: Args) -> anyhow::Result<()> {
    if args.next_is("tool") {
        args.command();
        return tool(args);
    }
    let folder = commit_dir()?;
    let SessionOptions { platform, device, out, quick, dry_run, options } = parse(args, &folder)?;
    let _batch = bench_scale::batch_lock(&folder)?;
    let out = out
        .unwrap_or_else(|| folder.join(format!("{}{}", platform.name(), if quick { "-quick" } else { "" })));
    let testkit = bench_scale::build_testkit(&folder)?;
    bench_scale::put_together(&folder, PRESET, Cook::Mobile, &[CellLevels::On])?;
    let app = App::load(platforms::SANDBOX)?;
    let bundle = platforms::bundle(platform, &app, &options)?;
    if dry_run {
        eprintln!(
            "dry run: bundled {} with the {} district; no device touched",
            bundle.path.display(),
            PRESET.name()
        );
        return Ok(());
    }

    // A device of the session's own, dropped (deleted or stopped) at the end, or the phone named.
    let (booted, id) = match device {
        None => {
            let booted = platforms::boot(platform, &app, &bundle)?;
            let id = booted.id().to_owned();
            (Some(booted), id)
        }
        Some(id) => (None, id),
    };
    let (phone, description) = platforms::session_device(platform, &id)?;
    let replays = committed_replays()?;
    let device = Device {
        platform,
        id,
        phone,
        key: fingerprint(description),
        build: build_key(&bundle.path, &app, &testkit, &replays)?,
    };
    // Refuse an incompatible folder before uninstalling anything on a connected phone.
    workspace::run(&mut device.command(&testkit, "check", &out, quick))?;
    if booted.is_none() {
        platforms::install_fresh(platform, &device.id, &app, &bundle)?;
    }
    drop(bundle); // The device has its own copy now.
    let ran = session(&device, &app, &testkit, &out, quick, &replays);
    drop(booted);
    ran?;
    eprintln!("the phone session's report: {}", out.join("report.md").display());
    Ok(())
}

struct Device {
    platform: Platform,
    id: String,
    phone: bool,
    key: String,
    build: String,
}

impl Device {
    fn command(&self, testkit: &Path, action: &str, out: &Path, quick: bool) -> Command {
        let platform = self.platform;
        let root = workspace::root();
        let mut session = Command::new(testkit);
        session.args(["phone", action, "--session"]).arg(root.join(SESSION));
        session.arg("--probes").arg(root.join(bench_scale::PROBES)).arg("--out").arg(out);
        session.args(["--os", if platform == Platform::Android { "android" } else { "ios" }]);
        session.args(["--target", platform.name()]);
        session.args(["--device-key", &self.key, "--build-key", &self.build]);
        if self.phone {
            session.arg("--phone");
        }
        if quick {
            session.arg("--quick");
        }
        session
    }
}

fn fingerprint(input: impl Hash) -> String {
    let mut hasher = DefaultHasher::new();
    input.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// A dirty checkout can produce different builds under the same commit key. Identify the actual APK
/// or iOS link and sealed resources, the testkit and the named replays while the bundle is held.
/// An iPhone install can sign the same link again with a fresh timestamp.
fn build_key(bundle: &Path, app: &App, testkit: &Path, replays: &[PathBuf]) -> anyhow::Result<String> {
    let mut command = Command::new("git");
    command.args(["hash-object", "--no-filters", "--"]);
    let link = if bundle.is_dir() {
        command.arg(bundle.join("Info.plist")).arg(bundle.join("_CodeSignature/CodeResources"));
        Some(platforms::executable_uuids(&bundle.join(&app.package))?)
    } else {
        command.arg(bundle);
        None
    };
    let hashes = workspace::output(command.arg(testkit).args(replays))?;
    Ok(fingerprint((bench_scale::commit_key()?, link, hashes, replays)))
}

/// Copies the replays onto the device and has the testkit take the session's readings there.
fn session(
    device: &Device,
    app: &App,
    testkit: &Path,
    out: &Path,
    quick: bool,
    replays: &[PathBuf],
) -> anyhow::Result<()> {
    let (platform, id) = (device.platform, device.id.as_str());
    let on_device = platforms::put_files(platform, id, app, replays, REPLAYS)?;
    let found = platforms::log_buffer(platform, id).unwrap_or_else(|error| {
        eprintln!("warning: {id}'s log buffer's size unread, so it isn't put back: {error:#}");
        None
    });
    widen_log(platform, id);
    eprintln!("put {} replays on {id} in {on_device}", replays.len());
    let mut session = device.command(testkit, "run", out, quick);
    session.args(["--replays", &on_device]);
    let tool = std::env::current_exe().context("finding xtask's own executable, the session's tool")?;
    session.arg("--tool").arg(tool).args([
        "phone-session",
        "tool",
        "--platform",
        platform.name(),
        "--device",
        id,
    ]);
    let ran = workspace::run(&mut session);
    if let Some(size) = found {
        // Put back what the device had, whatever the session did.
        if let Err(error) = platforms::set_log_buffer(platform, id, &size) {
            eprintln!("warning: couldn't put {id}'s log buffer back to {size}: {error:#}");
        }
    }
    ran
}

/// Every committed replay, so whichever a reading plays is there: about a megabyte in all.
fn committed_replays() -> anyhow::Result<Vec<PathBuf>> {
    let dir = workspace::root().join("tests/replays");
    let mut replays: Vec<PathBuf> = fs::read_dir(&dir)
        .with_context(|| format!("reading {}", dir.display()))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    replays.retain(|path| path.extension().is_some_and(|extension| extension == "sreplay"));
    replays.sort();
    ensure!(!replays.is_empty(), "no replay in {}", dir.display());
    Ok(replays)
}

/// The testkit's tool: `launch -- <sandbox arguments>` runs the installed sandbox on the device and prints its log
/// until it exits; `read <what>` prints one of the device's own readings.
#[allow(clippy::print_stdout, reason = "a reading is the command's output, which the testkit keeps")]
fn tool(mut args: Args) -> anyhow::Result<()> {
    let platform = args.required::<Platform>("--platform")?;
    let device = args.required::<String>("--device")?;
    match args.command().as_deref() {
        Some("launch") => {
            let app_args = args.finish(true)?;
            // Again before each launch, in case something set it back: the bench's last lines are the report's.
            widen_log(platform, &device);
            platforms::launch_on(platform, &device, &App::load(platforms::SANDBOX)?, &app_args)
        }
        Some("read") => {
            let what = args.command().context("read needs what to read")?;
            args.finish(false)?;
            print!("{}", platforms::read_device(platform, &device, &what)?);
            Ok(())
        }
        other => bail!("phone-session tool expects `launch` or `read`, not {other:?}"),
    }
}

/// Widens an Android device's log buffer, saying what logd answered. A device that refuses is warned of and
/// the session goes on: an arm whose log then loses its last lines stands failed in the report, never read.
fn widen_log(platform: Platform, device: &str) {
    match platforms::widen_log(platform, device) {
        Ok(Some(answer)) => eprintln!("{device}'s log buffer: {answer}"),
        Ok(None) => {}
        Err(error) => eprintln!("warning: {device}'s log buffer stays as it was: {error:#}"),
    }
}

/// `target/phone-session/<commit>/`: a session reads one tree.
fn commit_dir() -> anyhow::Result<PathBuf> {
    Ok(workspace::output_dir().join("phone-session").join(bench_scale::commit_key()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_bundles_the_district_and_keeps_device_selection_for_installation() {
        let folder = std::env::temp_dir();
        let parse = |args: &str| parse(Args::new(args.split_whitespace().map(str::to_owned)), &folder);
        for args in [
            "--platform android --device handset",
            "--platform android",
            "--platform ios --device handset --identity development --profile Cargo.toml",
            "--platform ios-sim",
        ] {
            let session = parse(args).unwrap();
            assert_eq!(session.device.as_deref(), args.contains("--device").then_some("handset"));
            assert!(session.options.device.is_none());
            assert!(session.options.release);
            assert_eq!(session.options.features, ["dev"]);
            assert_eq!(
                session.options.content,
                Some(bench_scale::content_folder(&folder, PRESET, Cook::Mobile, CellLevels::On))
            );
        }
        for args in [
            "--platform ios --device handset",
            "--platform ios --device handset --identity development",
            "--platform android --identity development",
            "--platform ios-sim --device handset",
        ] {
            assert!(parse(args).is_err(), "{args}");
        }
    }

    /// Every replay a reading or an arm names is committed, so the session's copy holds it.
    #[test]
    fn the_replays_the_session_plays_are_committed() {
        let replays = committed_replays().unwrap();
        let names: Vec<String> =
            replays.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect();
        let root = workspace::root();
        let prepared = |file: &str, name: &str| {
            names.iter().any(|have| have == name)
                || file == bench_scale::PROBES
                    && name.strip_suffix(".sreplay").is_some_and(|stem| bench_scale::CROWDS.contains(&stem))
        };
        for crowd in bench_scale::CROWDS {
            let filename = format!("{crowd}.sreplay");
            assert!(!prepared(SESSION, &filename));
            assert!(prepared(bench_scale::PROBES, &filename));
        }
        assert!(!prepared(bench_scale::PROBES, "crowd-other.sreplay"));
        for file in [SESSION, bench_scale::PROBES] {
            let text = fs::read_to_string(root.join(file)).unwrap();
            for named in text.split("{replays}/").skip(1) {
                let name = named.split('"').next().unwrap();
                assert!(prepared(file, name), "{file} plays {name}, which isn't prepared");
            }
        }
    }
}
