//! `sapphire_testkit`: runs test suites that need a built app, as a process, because nothing may
//! depend on a tool crate (rule R1). `cargo xtask golden` builds the sandbox and this binary,
//! then runs `golden`, `cargo xtask store-shots` runs `store-shots` and `cargo xtask counts` runs
//! `counts`, and `cargo xtask bench-scale` runs `scale`. `measure` reads lines and edges from two captures of one
//! shot.

use std::ffi::{OsStr, OsString};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use sapphire_testkit::counts;
use sapphire_testkit::flashes::{FlashAnalyser, Verdict, sort_frames};
use sapphire_testkit::golden::{self, Image, Thresholds};
use sapphire_testkit::look::{Lines, Region, Spread};
use sapphire_testkit::scale::{self, manifest::ScaleBench};
use sapphire_testkit::scenes::{self, DEFAULT_SCENE_TIMEOUT, MobileContent, Mode, Paths, Selection};
use sapphire_testkit::store_shots;

const USAGE: &str = "\
Usage:
  sapphire_testkit golden --sandbox <exe> [--dev-sandbox <exe>] --content <dir>
                          [--mobile-content <dir> [--mobile-cook-seconds <seconds>]]
                          --goldens <dir> --out <dir> [--update | --exact]
                          [--scene <name> | --shard <index>/<count>] [--scene-timeout <seconds>]
      Render the golden scenes with the sandbox and compare them with the goldens. A scene
      that says `dev: true` plays in --dev-sandbox, the sandbox built with `--features dev`;
      a run that selects one without it fails before any scene. --content is the desktop cook,
      and --mobile-content the mobile one, which a scene that says `cook: mobile` draws, with
      the same rule: only Metal draws those, so a run on another backend leaves them out and
      names them. --mobile-cook-seconds is how long that cook took, for the run's last line.
      --shard renders slice <index> of <count> (from 1), so CI can split a backend's scenes
      across runners: split by the scenes' CI times for the family SAPPHIRE_GPU_BACKEND
      forces (vulkan: lavapipe, dx12: WARP), otherwise every <count>-th scene. The last slice
      takes every scene that draws the mobile cook, so one runner cooks it.
      --scene-timeout stops a scene's sandbox after that long and fails the scene
      (default 900). Each scene's output is in <out>/<scene>.log, and every scene's time
      in <out>/timings.json. --exact also requires PNG equality (except approved look
      changes), captures both sides of live pairs and writes <out>/exact.txt.
  sapphire_testkit golden-needs --goldens <dir> [--exact] [--scene <name> | --shard <index>/<count>]
      Print what the scenes the same selection picks need past the shipping sandbox and the
      desktop cook, a line each: `dev-sandbox`, `mobile-content`. `cargo xtask golden` asks
      before building or cooking either.
  sapphire_testkit store-shots --sandbox <exe> --content <dir> --tests <dir> --out <dir>
                               [--scene-timeout <seconds>]
      Draw the stores' screenshots (sapphire_testkit::store_shots) into <out>/<store>/<size>/
      <language>/, emptied first, with each capture's log in <out>/logs/.
  sapphire_testkit counts-needs [<walk>...]
      Print dev-sandbox and/or mobile-content for these walks, or all if no walk is given.
  sapphire_testkit counts --sandbox <exe> --content <dir> [--mobile-content <dir>] --table <file>
                          --out <dir> [--sources <dir>] [--mobile-sources <dir>] [--update]
                          [--differences <file>] [--walk <name>]... [--dev-sandbox <exe>]
                          [--repository <dir>] [--walk-timeout <seconds>]
  sapphire_testkit counts --table <file> --differences <file> --refresh <dir> [--refresh <dir>]...
      Walk the benchmark district's tour with the sandbox's walk bench at each tier's
      settings, dusk and night, and compare each walk's count rows with the table: one line
      for each row that moved, with what the table holds, what the walk saw and which way.
      --content is a desktop cook with the district's pack and a release manifest naming it,
      which the desktop tiers read, and --mobile-content the same for the mobile cook, which
      the phone tiers read (`cargo xtask counts` makes both). --sources is the district's generated sources, whose
      digest the table names, and --mobile-sources the phones' district's, beside it. --walk runs one walk (more than once for more); --update
      rewrites those walks' rows. Each walk's log is <out>/<walk>.log, and what every walk
      counted is <out>/counts.txt, a table (sapphire_testkit::counts). A phone walk needs
      --mobile-content. Exit test 15's day and the fight with effects at their caps read the
      repository's files, from --repository, its root, and the fight a dev build, --dev-sandbox.
      --differences holds each walk to the table plus a GPU family's
      differences from it (tests/counts/district-ci-<family>.txt, sapphire_testkit::counts::differences);
      without it the table holds exactly. --refresh rewrites the differences file from finished
      runs' folders, each with the counts.txt a run wrote (CI's scale-lane-<walk> artifacts),
      walking nothing, keeping each line's reason and naming each new line, which needs one.
  sapphire_testkit scale plan --manifest <file> [--smoke] [--out <dir>]
  sapphire_testkit scale run --manifest <file> --sandbox <exe> --desktop <dir> --mobile <dir>
                             --replays <dir> --out <dir> [--smoke] [--sitting <n> | --sittings <first>-<last> | --counts]
  sapphire_testkit scale calibrate --manifest <file> --out <dir> [--smoke] [--with <unit>]...
  sapphire_testkit scale run --manifest <file> --out <dir> --device <name> [--tier <name>]...
                             [--smoke] --launch <program> [<argument>...]
  sapphire_testkit scale preset --manifest <file> [--device <name>]
  sapphire_testkit scale report --manifest <file> --out <dir> [--baseline <dir>] [--commit <name>]
                                [--reference <file>] [--smoke]
      The benches at scale (sapphire_testkit::scale, `cargo xtask bench-scale`). `plan` prints the
      manifest's sittings and their minutes by tier, and with --out what is done. `run` runs one
      sitting, the next with a unit left unless --sitting names one, skipping complete units, or
      with --counts every run of counts alone; it takes no gate slot. --desktop and --mobile are
      sibling packs under <preset>/ or <preset>/with-content/, named desktop and mobile.
      Include the sibling cooks any variant names. Each unit writes <out>/<unit>.log and
      .status (and .csv where its run traces). --smoke requests up to 200 frames at 320x180.
      Replays finish whole laps. Smoke reports check the logs without judging budgets or references.
      With --device, `run` runs the units that walk on that device (on the tiers --tier names, or
      all), each through --launch and its arguments, which take everything after it: given `--`
      and the unit's sandbox arguments, it starts the sandbox on the booted device and prints its
      log (`cargo xtask bench-scale device` passes `xtask bench-scale launch`). It then prints the
      device's verdict lines and fails on a fail. `preset` prints the preset the batch mounts, or
      the device's.
      `report` writes <out>/report.md from the logs, beside the baseline's folder of logs named
      as the runs they stand beside, and fails on counts that moved where they must be exact.
      With --reference (bench/reference.ron, M6 B10) it judges every budgeted row at its line
      times its factor on the Mac Studio too, and fails on a row over it.
  sapphire_testkit scale studio --manifest <file> --out <dir> --commit <anchor> --reference <file>
                                [--write]
      The Mac Studio's side of the reference (M6 B0): for each figure of the anchor --commit
      names whose unit is the manifest's, the median of <out>'s valid rounds (a display lock its
      slow frames read with a chance of 0.01 or more, and a quiet machine, on every row; rounds
      past the manifest's count the folder holds count too), named as the manifest's units. Prints
      each figure with its factor and rounds; --write writes them into the reference as `studio`,
      and drops the `studio` of a figure whose row rounds here read, every one of them void.
  sapphire_testkit phone run --session <file> --probes <file> --out <dir> --os ios|android
                             --target <name> [--phone] [--quick] --replays <path on the device>
                             --device-key <hex> --build-key <hex> --tool <program> [<argument>...]
  sapphire_testkit phone check --session <file> --probes <file> --out <dir> --os ios|android
                               --target <name> [--phone] [--quick] --device-key <hex> --build-key <hex>
  sapphire_testkit phone report --session <file> --probes <file> --out <dir> --os ios|android
                                --target <name> [--phone] [--quick]
      The phone session (sapphire_testkit::phone, `cargo xtask phone-session`, M6 X3): each of
      the session's readings in order on one device, B9's phone arms and X3's from --probes one
      round each, the sittings and windows in the device's window, then <out>/report.md, each
      reading with what it decides and what it feeds. --tool and its arguments take everything
      after it: given `launch -- <sandbox arguments>` it runs the sandbox on the device and
      prints its log, with its status; given `read <what>` it prints a reading of the device's
      (surfaces, battery, thermal, brightness). --target names the device in the units' names;
      without --phone it is a simulator or the emulator, where what needs a phone's sensors,
      power or counters is marked so. --quick runs the arms at 200 frames at 320x180 and each
      sitting a minute. Only complete steps on the same device and build (xtask's fingerprints)
      and with the same manifests resume. `report` checks the original target and mode.
  sapphire_testkit golden-mobile-args <goldens> <scene>
      Resolve one mobile scene for the Android device check. Print each sandbox argument on its own line.
  sapphire_testkit measure <with lines.png> <without lines.png> [--region <x,y,width,height>]
      Measure two captures of one shot, drawn with lines and without (the sandbox's
      --outline-distance 0), over the region or the whole image, in output pixels: the
      lines' strength (width times darkness), contrast and width, and the spread of the
      second capture's edges (sapphire_testkit::look). Compare two scales or tiers of a
      shot by their ratios.
  sapphire_testkit compare <reference.png> <capture.png>
      Compare two images as a golden is compared: FLIP's mean, p99, worst 16x16 tile and
      maximum, and whether the golden gates pass.
  sapphire_testkit flashes <dir> [--rate <frames a second>] [--frames <length>] [--trace]
      Run WCAG 2.3.1's general and red flash tests over the .png frames in <dir>, in the
      order of their names (numeric for a single <stem>-<number> series), captured at
      --rate (default 60). Include only the numbered PNGs. Refuses fewer frames than a
      second's, or than --frames, the sequence's length (a fight's ticks with
      --capture-frames <ticks> --capture-step 1), as too short to judge. One line of the most
      transitions a second over a quarter of a 10-degree field and the largest share of a
      field over the limit, for each test (sapphire_testkit::flashes). --trace adds a
      line for each frame where a field made a transition, with the most any field made
      in the second ending there. Fails a sequence that doesn't pass.";

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.iter().take(2).any(|arg| arg == "--help" || arg == "-h") {
        return match writeln!(std::io::stdout().lock(), "{USAGE}") {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    match run(args) {
        Ok(failures) if failures.is_empty() => ExitCode::SUCCESS,
        Ok(failures) => {
            eprintln!("{} failed:\n  {}", failures.len(), failures.join("\n  "));
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("error: {error}\n\n{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<OsString>) -> Result<Vec<String>, String> {
    // A capture path need not be Unicode, including the directory containing a frame sequence.
    match args.first().and_then(|arg| arg.to_str()) {
        Some("measure") => return measure(&args[1..]).map(|()| Vec::new()),
        Some("compare") => return compare(&args[1..]).map(|()| Vec::new()),
        Some("flashes") => return flashes(&args[1..]),
        _ => {}
    }
    let mut args = args
        .into_iter()
        .map(|arg| arg.into_string().map_err(|arg| format!("expected a Unicode argument, got {arg:?}")))
        .collect::<Result<Vec<_>, _>>()?;
    match args.first().map(String::as_str) {
        Some("golden" | "store-shots") => {}
        Some("golden-mobile-args") => return mobile_args(&args[1..]).map(|()| Vec::new()),
        Some("golden-needs") => return golden_needs(args.split_off(1)).map(|()| Vec::new()),
        Some("counts-needs") => {
            let walks = counts::select(&args[1..])?;
            print_needs(walks.iter().any(|w| w.tour.dev), walks.iter().any(|w| w.is_phone()));
            return Ok(Vec::new());
        }
        Some("counts") => return counts(args.split_off(1)),
        Some("scale") => return scale(args.split_off(1)),
        Some("phone") => return phone(args.split_off(1)),
        _ => {
            return Err(
                "expected the `golden`, `golden-needs`, `golden-mobile-args`, `store-shots`, `counts-needs`, `counts`, `scale`, `phone`, `measure`, \
                 `compare` or `flashes` command"
                    .into(),
            );
        }
    }
    let shots = args.remove(0) == "store-shots";
    let mut flag = |name: &str| args.iter().position(|arg| arg == name).map(|i| args.remove(i)).is_some();
    let mode = if !shots && flag("--update") { Mode::Update } else { Mode::Compare };
    let exact = !shots && flag("--exact");
    if exact && mode == Mode::Update {
        return Err("--exact and --update can't be combined".to_owned());
    }
    let mut value = |name: &str| -> Result<Option<String>, String> {
        let Some(i) = args.iter().position(|arg| arg == name) else { return Ok(None) };
        args.remove(i);
        (i < args.len()).then(|| args.remove(i)).map(Some).ok_or_else(|| format!("{name} needs a value"))
    };
    let dev_sandbox = value("--dev-sandbox")?.map(PathBuf::from);
    let mobile_content = value("--mobile-content")?.map(PathBuf::from);
    let mobile_cook = value("--mobile-cook-seconds")?
        .map(|text| whole_seconds("--mobile-cook-seconds", &text))
        .transpose()?;
    let mut path = |name: &str| value(name)?.map(PathBuf::from).ok_or_else(|| format!("missing {name}"));
    if shots {
        if dev_sandbox.is_some() {
            return Err(
                "store-shots plays every shot in the shipping sandbox: it takes no --dev-sandbox".into()
            );
        }
        if mobile_content.is_some() || mobile_cook.is_some() {
            return Err("store-shots draws the desktop cook alone: it takes no --mobile-content".into());
        }
        let paths = store_shots::Paths {
            sandbox: path("--sandbox")?,
            content: path("--content")?,
            tests: path("--tests")?,
            out: path("--out")?,
        };
        let timeout = timeout(value("--scene-timeout")?)?;
        if let Some(unexpected) = args.first() {
            return Err(format!("unexpected argument `{unexpected}`"));
        }
        return store_shots::run(&paths, timeout);
    }
    if mobile_content.is_none() && mobile_cook.is_some() {
        return Err("--mobile-cook-seconds is --mobile-content's".into());
    }
    let paths = Paths {
        sandbox: path("--sandbox")?,
        dev_sandbox,
        content: path("--content")?,
        mobile: mobile_content.map(|dir| MobileContent { dir, cook: mobile_cook }),
        goldens: path("--goldens")?,
        out: path("--out")?,
    };
    let scene = value("--scene")?;
    let shard = value("--shard")?.map(|text| text.parse()).transpose()?;
    let timeout = timeout(value("--scene-timeout")?)?;
    if let Some(unexpected) = args.first() {
        return Err(format!("unexpected argument `{unexpected}`"));
    }
    let selection = selection(scene.as_deref(), shard)?;
    if exact {
        scenes::exact::run(&paths, selection, timeout)
    } else {
        scenes::run(&paths, mode, selection, timeout)
    }
}

/// The scenes `--scene` or `--shard` pick, or all.
fn selection(scene: Option<&str>, shard: Option<scenes::Shard>) -> Result<Selection<'_>, String> {
    match (scene, shard) {
        (None, None) => Ok(Selection::All),
        (Some(name), None) => Ok(Selection::Scene(name)),
        (None, Some(shard)) => Ok(Selection::Shard(shard)),
        (Some(_), Some(_)) => Err("--scene and --shard can't be combined".into()),
    }
}

/// `golden-needs`: what the selection's scenes need that a run doesn't always build or cook.
fn golden_needs(mut args: Vec<String>) -> Result<(), String> {
    let exact = args.iter().position(|arg| arg == "--exact").map(|i| args.remove(i)).is_some();
    let mut value = |name: &str| -> Result<Option<String>, String> {
        let Some(i) = args.iter().position(|arg| arg == name) else { return Ok(None) };
        args.remove(i);
        (i < args.len()).then(|| args.remove(i)).map(Some).ok_or_else(|| format!("{name} needs a value"))
    };
    let goldens = value("--goldens")?.map(PathBuf::from).ok_or("missing --goldens")?;
    let scene = value("--scene")?;
    let shard = value("--shard")?.map(|text| text.parse()).transpose()?;
    if let Some(unexpected) = args.first() {
        return Err(format!("unexpected argument `{unexpected}`"));
    }
    let requirements = if exact { scenes::exact::needs } else { scenes::needs };
    let needs = requirements(&goldens, selection(scene.as_deref(), shard)?)?;
    print_needs(needs.dev_sandbox, needs.mobile_content);
    Ok(())
}

#[allow(clippy::print_stdout, reason = "the words are the command's output, for xtask to read")]
fn print_needs(dev: bool, mobile: bool) {
    if dev {
        println!("dev-sandbox");
    }
    if mobile {
        println!("mobile-content");
    }
}

/// `counts`: the scale lane's walks against its table.
fn counts(mut args: Vec<String>) -> Result<Vec<String>, String> {
    let refresh = args.iter().any(|arg| arg == "--refresh");
    let mode = if !refresh && flag_in(&mut args, "--update") { Mode::Update } else { Mode::Compare };
    let mut value = |name: &str| -> Result<Option<String>, String> {
        let Some(i) = args.iter().position(|arg| arg == name) else { return Ok(None) };
        args.remove(i);
        (i < args.len()).then(|| args.remove(i)).map(Some).ok_or_else(|| format!("{name} needs a value"))
    };
    if refresh {
        let mut folders = Vec::new();
        while let Some(folder) = value("--refresh")? {
            folders.push(PathBuf::from(folder));
        }
        let table = value("--table")?.ok_or("--refresh needs --table")?;
        let differences = value("--differences")?.ok_or("--refresh needs --differences")?;
        finish(&args)?;
        return counts::refresh_differences(table.as_ref(), differences.as_ref(), &folders);
    }
    let mut walks = Vec::new();
    while let Some(walk) = value("--walk")? {
        walks.push(walk);
    }
    let mut named = |name: &str| value(name).map(|found| found.map(PathBuf::from));
    let sandbox = named("--sandbox")?;
    let dev_sandbox = named("--dev-sandbox")?;
    let repository = named("--repository")?;
    let content = named("--content")?;
    let mobile_content = named("--mobile-content")?;
    let table = named("--table")?;
    let differences = named("--differences")?;
    let out = named("--out")?;
    let sources = named("--sources")?;
    let mobile_sources = named("--mobile-sources")?;
    let walk_timeout = value("--walk-timeout")?;
    if let Some(unexpected) = args.first() {
        return Err(format!("unexpected argument `{unexpected}`"));
    }
    let missing = |name: &str| format!("missing {name}");
    let paths = counts::Paths {
        sandbox: sandbox.ok_or_else(|| missing("--sandbox"))?,
        dev_sandbox,
        repository,
        content: content.ok_or_else(|| missing("--content"))?,
        mobile_content,
        table: table.ok_or_else(|| missing("--table"))?,
        differences,
        out: out.ok_or_else(|| missing("--out"))?,
        sources,
        mobile_sources,
    };
    let timeout = seconds("--walk-timeout", walk_timeout, counts::DEFAULT_WALK_TIMEOUT)?;
    counts::run(&paths, mode, &walks, timeout)
}

/// `phone`: the phone session on a device, or its report from what a session left (M6 X3).
fn phone(mut args: Vec<String>) -> Result<Vec<String>, String> {
    use sapphire_testkit::phone::{Os, Session, Target};
    if args.is_empty() {
        return Err("phone expects `check`, `run` or `report`".into());
    }
    let command = args.remove(0);
    // `--tool` takes every argument after it, its program's own.
    if command != "run" && args.iter().any(|arg| arg == "--tool") {
        return Err("--tool goes with phone run".into());
    }
    let tool = args.iter().position(|arg| arg == "--tool").map(|i| args.split_off(i).split_off(1));
    let mut flag = |name: &str| args.iter().position(|arg| arg == name).map(|i| args.remove(i)).is_some();
    let (quick, is_phone) = (flag("--quick"), flag("--phone"));
    let mut value = |name: &str| -> Result<String, String> {
        let i = args.iter().position(|arg| arg == name).ok_or_else(|| format!("missing {name}"))?;
        args.remove(i);
        (i < args.len()).then(|| args.remove(i)).ok_or_else(|| format!("{name} needs a value"))
    };
    let read = |path: &str| std::fs::read_to_string(path).map_err(|e| format!("failed to read {path}: {e}"));
    let probes = read(&value("--probes")?)?;
    let session = read(&value("--session")?)?;
    let out = PathBuf::from(value("--out")?);
    let os = match value("--os")?.as_str() {
        "ios" => Os::Ios,
        "android" => Os::Android,
        other => return Err(format!("--os expects ios or android, not {other:?}")),
    };
    let target = Target { os, phone: is_phone, name: value("--target")? };
    let session = Session::parse(&session, &probes, target, quick)?;
    match command.as_str() {
        "check" | "run" => {
            let device = value("--device-key")?;
            let build = value("--build-key")?;
            if command == "check" {
                finish(&args)?;
                session.check(&out, Some((&device, &build)))?;
                return Ok(Vec::new());
            }
            let replays = value("--replays")?;
            let tool = tool.ok_or("the session needs --tool <program> [<argument>...]")?;
            finish(&args)?;
            session.run(&out, &device, &build, &tool, &replays)
        }
        "report" => {
            finish(&args)?;
            let path = out.join("report.md");
            std::fs::write(&path, session.report(&out)?)
                .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
            eprintln!("wrote {}", path.display());
            Ok(Vec::new())
        }
        other => Err(format!("phone expects `check`, `run` or `report`, not {other:?}")),
    }
}

/// `scale`: the benches at scale's plan, a sitting of them, or their report.
#[allow(clippy::print_stdout, reason = "the plan and the report's path are the command's output")]
fn scale(mut args: Vec<String>) -> Result<Vec<String>, String> {
    if args.is_empty() {
        return Err("scale expects `plan`, `run`, `calibrate`, `preset`, `report` or `studio`".into());
    }
    let command = args.remove(0);
    // `--launch` takes every argument after it, its program's own.
    let launch = args.iter().position(|arg| arg == "--launch").map(|i| args.split_off(i).split_off(1));
    let mut flag = |name: &str| args.iter().position(|arg| arg == name).map(|i| args.remove(i)).is_some();
    let smoke = flag("--smoke").then_some(scale::manifest::SMOKE);
    let counts = flag("--counts");
    if counts && command != "run" {
        return Err("--counts goes with scale run".into());
    }
    if smoke.is_some() && matches!(command.as_str(), "preset" | "studio") {
        return Err(format!("scale {command} takes no --smoke"));
    }
    if launch.is_some() && command != "run" {
        return Err("--launch goes with scale run".into());
    }
    let mut value = |name: &str| -> Result<Option<String>, String> {
        let Some(i) = args.iter().position(|arg| arg == name) else { return Ok(None) };
        args.remove(i);
        (i < args.len()).then(|| args.remove(i)).map(Some).ok_or_else(|| format!("{name} needs a value"))
    };
    let manifest_path = value("--manifest")?.ok_or("missing --manifest")?;
    let text = std::fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed to read {manifest_path}: {e}"))?;
    let manifest = ScaleBench::parse(&text).map_err(|error| format!("{manifest_path}: {error}"))?;
    let out = value("--out")?.map(PathBuf::from);
    let device = value("--device")?;
    if launch.is_some() && device.is_none() {
        return Err("--launch runs a device's units: it goes with --device".into());
    }
    match (command.as_str(), device) {
        ("plan", None) => {
            let (sandbox, desktop, mobile, replays) =
                (PathBuf::new(), PathBuf::new(), PathBuf::new(), PathBuf::new());
            let paths = out.map(|out| scale::Paths { sandbox, desktop, mobile, replays, out });
            finish(&args)?;
            if let Some(paths) = &paths {
                scale::preparation::verify(&manifest, &paths.out, smoke)?;
            }
            print!("{}", scale::plan(&manifest, smoke, paths.as_ref()));
            Ok(Vec::new())
        }
        ("run", Some(device)) => {
            let mut tiers = Vec::new();
            while let Some(tier) = value("--tier")? {
                tiers.push(tier);
            }
            let out = out.ok_or("missing --out")?;
            let launch = launch.ok_or("a device's units need --launch <program> [<argument>...]")?;
            if counts || launch.is_empty() {
                return Err("--device takes --launch <program>, and not --counts".into());
            }
            finish(&args)?;
            scale::run_on_device(&manifest, &out, &device, &tiers, &launch, smoke)
        }
        ("preset", device) => {
            if out.is_some() {
                return Err("scale preset takes no --out".into());
            }
            finish(&args)?;
            let preset = match device {
                None => &manifest.preset,
                Some(name) => {
                    let index = manifest
                        .device(&name)
                        .ok_or_else(|| format!("the manifest lists no device {name:?}"))?;
                    &manifest.devices[index].preset
                }
            };
            println!("{preset}");
            Ok(Vec::new())
        }
        ("run", None) => {
            let mut path =
                |name: &str| value(name)?.map(PathBuf::from).ok_or_else(|| format!("missing {name}"));
            let paths = scale::Paths {
                sandbox: path("--sandbox")?,
                desktop: path("--desktop")?,
                mobile: path("--mobile")?,
                replays: path("--replays")?,
                out: out.ok_or("missing --out")?,
            };
            let sitting = value("--sitting")?;
            let range = value("--sittings")?;
            finish(&args)?;
            if let Some(range) = range {
                if sitting.is_some() || counts {
                    return Err("--sittings takes neither --sitting nor --counts".into());
                }
                let numbers =
                    range.split_once('-').and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)));
                let (first, last) = numbers
                    .ok_or_else(|| format!("--sittings expects a range of numbers, 13-40, got {range:?}"))?;
                return scale::run(&manifest, &paths, scale::Select::Sittings(first, last), smoke);
            }
            let select = match (sitting, counts) {
                (None, false) => scale::Select::Next,
                (None, true) => scale::Select::Counts,
                (Some(number), false) => scale::Select::Sitting(
                    number
                        .parse()
                        .map_err(|_| format!("--sitting expects a number from 1, got {number:?}"))?,
                ),
                (Some(_), true) => return Err("--sitting and --counts can't be combined".into()),
            };
            scale::run(&manifest, &paths, select, smoke)
        }
        ("calibrate", None) => {
            let out = out.ok_or("missing --out")?;
            let mut with = Vec::new();
            while let Some(unit) = value("--with")? {
                with.push(unit);
            }
            finish(&args)?;
            scale::preparation::verify(&manifest, &out, smoke)?;
            eprint!("{}", scale::limits::calibrate(&manifest, &out, smoke, &with)?);
            Ok(Vec::new())
        }
        ("report", None) => {
            let out = out.ok_or("missing --out")?;
            let baseline = value("--baseline")?.map(PathBuf::from);
            let commit = value("--commit")?.unwrap_or_else(|| out.display().to_string());
            let reference = value("--reference")?
                .map(|path| {
                    let text =
                        std::fs::read_to_string(&path).map_err(|e| format!("failed to read {path}: {e}"))?;
                    scale::reference::Reference::parse(&text).map_err(|e| format!("{path}: {e}"))
                })
                .transpose()?;
            finish(&args)?;
            let inputs = scale::report::Inputs {
                manifest: &manifest,
                logs: &out,
                baseline: baseline.as_deref(),
                reference: reference.as_ref(),
                commit: &commit,
                smoke: smoke.is_some(),
            };
            let (text, failures) = scale::report::report(&inputs);
            let written = out.join("report.md");
            std::fs::write(&written, text)
                .map_err(|e| format!("failed to write {}: {e}", written.display()))?;
            println!("{}", written.display());
            Ok(failures)
        }
        ("studio", None) => {
            let out = out.ok_or("missing --out")?;
            let commit =
                value("--commit")?.ok_or("missing --commit, the anchor the folder's rounds are of")?;
            let path = value("--reference")?.ok_or("missing --reference")?;
            let write = flag_in(&mut args, "--write");
            finish(&args)?;
            let text = std::fs::read_to_string(&path).map_err(|e| format!("failed to read {path}: {e}"))?;
            let reference = scale::reference::Reference::parse(&text).map_err(|e| format!("{path}: {e}"))?;
            let inputs = scale::report::Inputs {
                manifest: &manifest,
                logs: &out,
                baseline: None,
                reference: None,
                commit: &commit,
                smoke: false,
            };
            let filled = scale::report::studio::fill(&inputs, &reference, &text)?;
            print!("{}", filled.table);
            if write {
                scale::reference::Reference::parse(&filled.text)
                    .map_err(|e| format!("the filled reference: {e}"))?;
                std::fs::write(&path, &filled.text).map_err(|e| format!("failed to write {path}: {e}"))?;
                println!("wrote {path}");
            }
            Ok(Vec::new())
        }
        (_, Some(_)) => Err("--device goes with `run` and `preset`".into()),
        (other, None) => Err(format!(
            "scale expects `plan`, `run`, `calibrate`, `preset`, `report` or `studio`, not {other:?}"
        )),
    }
}

/// Takes a flag from `args`, saying whether it was there.
fn flag_in(args: &mut Vec<String>, name: &str) -> bool {
    args.iter().position(|arg| arg == name).map(|i| args.remove(i)).is_some()
}

/// Fails on an argument nothing took.
fn finish(args: &[String]) -> Result<(), String> {
    args.first().map_or(Ok(()), |unexpected| Err(format!("unexpected argument `{unexpected}`")))
}

/// `--scene-timeout`'s value, or the default.
fn timeout(text: Option<String>) -> Result<Duration, String> {
    seconds("--scene-timeout", text, DEFAULT_SCENE_TIMEOUT)
}

/// A flag's whole seconds from 1, or `default`.
fn seconds(flag: &str, text: Option<String>, default: Duration) -> Result<Duration, String> {
    text.map_or(Ok(default), |text| whole_seconds(flag, &text))
}

fn whole_seconds(flag: &str, text: &str) -> Result<Duration, String> {
    match text.parse::<u64>() {
        Ok(seconds) if seconds > 0 => Ok(Duration::from_secs(seconds)),
        _ => Err(format!("invalid {flag} {text:?}: expected whole seconds from 1")),
    }
}

/// Android uses `compare`'s default gates and bundles the mobile cook without external fixture paths.
#[allow(clippy::print_stdout, reason = "one argument per line for xtask")]
fn mobile_args(args: &[String]) -> Result<(), String> {
    let [dir, name] = args else { return Err("golden-mobile-args expects a directory and scene".into()) };
    let scene = scenes::scenes(dir.as_ref())?
        .into_iter()
        .find(|scene| &scene.name == name)
        .ok_or_else(|| format!("no golden scene {name}"))?;
    if scene.cook != scenes::Cook::Mobile
        || scene.thresholds != Thresholds::default()
        || scene
            .args
            .iter()
            .any(|arg| arg.is_empty() || arg.contains(['\r', '\n']) || arg.starts_with("tests/"))
    {
        return Err(format!(
            "{name} requires a mobile scene with default gates and self-contained arguments"
        ));
    }
    for arg in scene.args {
        println!("{arg}");
    }
    Ok(())
}

#[test]
fn the_android_pair_uses_the_committed_mobile_scenes_and_default_gates() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/golden");
    for scene in ["cook-face-mobile-low", "cook-pit-mobile-low"] {
        mobile_args(&[dir.to_owned(), scene.to_owned()]).unwrap();
    }
    assert!(mobile_args(&[dir.to_owned(), "water-falls-mobile-low".to_owned()]).is_err());
}

/// `measure`: prints one line of the two captures' lines and edges.
#[allow(clippy::print_stdout, reason = "the line is the command's output, for scripts to read")]
fn measure(args: &[OsString]) -> Result<(), String> {
    let (paths, region) = match args {
        [with, without] => ([with, without], None),
        [with, without, flag, region] if flag == "--region" => {
            let region = region.to_str().ok_or("--region expects text")?;
            ([with, without], Some(region.parse::<Region>()?))
        }
        _ => return Err("measure expects two captures and an optional --region".into()),
    };
    let [with, without] = paths.map(|path| read(path));
    let (with, without) = (with?, without?);
    let region = region.unwrap_or(Region::of(&with));
    let lines = Lines::between(&with, &without, region)?;
    let spread = Spread::of(&without, region, |_, _| false)?;
    println!(
        "lines_strength={:.1} lines_contrast={:.4} lines_width={:.1} edge_total={:.3} edge_spread={:.1}",
        lines.strength,
        lines.contrast(),
        lines.width(),
        spread.total,
        spread.width(),
    );
    Ok(())
}

/// `compare`: prints one line of FLIP's numbers for a capture against a reference.
#[allow(clippy::print_stdout, reason = "the line is the command's output, for scripts to read")]
fn compare(args: &[OsString]) -> Result<(), String> {
    let [reference, capture] = args else { return Err("compare expects a reference and a capture".into()) };
    let thresholds = Thresholds::default();
    let comparison = golden::compare(&read(reference)?, &read(capture)?, &thresholds)
        .map_err(|error| error.to_string())?;
    println!(
        "flip_mean={:.4} flip_p99={:.4} worst_tile={:.4} max={:.4} gates={}",
        comparison.mean,
        comparison.percentile_value,
        comparison.worst_tile,
        comparison.max,
        if comparison.passes(&thresholds) { "pass" } else { "fail" },
    );
    Ok(())
}

/// `flashes`: prints one line of WCAG 2.3.1's flash tests over a directory of frames, in the
/// order of their names, and fails a sequence that doesn't pass.
#[allow(clippy::print_stdout, reason = "the line is the command's output, for scripts to read")]
fn flashes(args: &[OsString]) -> Result<Vec<String>, String> {
    let (mut dir, mut rate, mut length, mut trace) = (None, 60, None, false);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let mut number = |flag: &str, what: &str| {
            let value = args.next().ok_or_else(|| format!("{flag} expects {what}"))?;
            value
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
                .ok_or_else(|| format!("invalid {flag} {value:?}: expected {what}"))
        };
        match arg.to_str() {
            Some("--trace") => trace = true,
            Some("--rate") => rate = number("--rate", "frames a second")?,
            Some("--frames") => length = Some(number("--frames", "the sequence's length in frames")?),
            _ if dir.is_none() && !arg.as_encoded_bytes().starts_with(b"--") => dir = Some(Path::new(arg)),
            _ => {
                return Err(
                    "flashes expects a directory of frames, an optional --rate, --frames and --trace".into(),
                );
            }
        }
    }
    let Some(dir) = dir else { return Err("flashes expects a directory of frames".into()) };
    let entries = std::fs::read_dir(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
    let dir = dir.display();
    let mut frames = entries
        .map(|entry| entry.map(|entry| entry.path()).map_err(|error| format!("{dir}: {error}")))
        .collect::<Result<Vec<_>, _>>()?;
    frames.retain(|path| path.extension().is_some_and(|extension| extension == "png"));
    sort_frames(&mut frames);
    let Some((path, rest)) = frames.split_first() else { return Err(format!("{dir} has no .png frames")) };
    let first = Image::read_png(path).map_err(|error| error.to_string())?;
    let mut analyser =
        FlashAnalyser::new(first.width, first.height, rate).map_err(|error| error.to_string())?;
    analyser.push(&first).map_err(|error| format!("{}: {error}", path.display()))?;
    for path in rest {
        let frame = Image::read_png(path).map_err(|error| error.to_string())?;
        analyser.push(&frame).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    let report = analyser.report(length).map_err(|error| format!("{dir}: {error}"))?;
    if trace {
        let [general, red] = analyser.trace();
        for (frame, (general, red)) in general.iter().zip(red).enumerate() {
            if general.transition || red.transition {
                let direction = |ways: [bool; 2], up: &'static str, down: &'static str| match ways {
                    [true, true] => "both",
                    [true, false] => up,
                    [false, true] => down,
                    _ => "-",
                };
                println!(
                    "trace frame={frame} general={} red={} luminance={} saturated_red={}",
                    general.most,
                    red.most,
                    direction(general.directions, "rise", "fall"),
                    direction(red.directions, "to", "from"),
                );
            }
        }
        for (test, verdict) in [("general", report.general), ("red", report.red)] {
            if let Some((frame, _)) = verdict.rate_at {
                let frames: Vec<String> = (0..128)
                    .filter(|bit| (verdict.rate_frames >> bit) & 1 != 0)
                    .map(|bit| (frame - bit).to_string())
                    .rev()
                    .collect();
                println!("trace {test}_transitions={}", frames.join(","));
            }
        }
    }
    let at = |verdict: &Verdict| match verdict.rate_at.or(verdict.area_at) {
        Some((frame, field)) => format!("{frame}@{},{},{},{}", field.x, field.y, field.width, field.height),
        None => "-".to_owned(),
    };
    println!(
        "frames={} rate={rate} size={}x{} general_rate={} general_area={:.3} general_at={} red_rate={} \
         red_area={:.3} red_at={} wcag_2_3_1={}",
        report.frames,
        first.width,
        first.height,
        report.general.rate,
        report.general.area,
        at(&report.general),
        report.red.rate,
        report.red.area,
        at(&report.red),
        if report.passes() { "pass" } else { "fail" },
    );
    if !report.passes() {
        eprintln!(
            "The transition count is conservative. Separate areas changing in the same direction can count in succession. See --trace for directions."
        );
    }
    Ok(if report.passes() { Vec::new() } else { vec![format!("{dir} fails WCAG 2.3.1's flash tests")] })
}

fn read(path: &OsStr) -> Result<Image, String> {
    Image::read_png(Path::new(path)).map_err(|error| error.to_string())
}

#[test]
fn options_belong_to_the_command_that_uses_them() {
    for (line, unused) in [
        ("store-shots --sandbox x --content x --tests x --out x --update", "--update"),
        ("counts --refresh x --table x --differences x --walk-timeout bad", "--walk-timeout"),
        ("phone report --tool x", "--tool"),
        ("scale plan --counts", "--counts"),
        ("scale preset --smoke", "--smoke"),
    ] {
        let error = run(line.split_whitespace().map(OsString::from).collect()).unwrap_err();
        assert!(error.contains(unused), "{line}: {error}");
    }
    for form in ["scale calibrate", "--with <unit>", "--sittings <first>-<last>"] {
        assert!(USAGE.contains(form));
    }
}

#[cfg(unix)]
#[test]
fn frame_paths_are_native_but_numeric_flags_require_text() {
    use std::os::unix::ffi::OsStringExt;
    let raw = OsString::from_vec(vec![0xff]);
    let error = run(vec!["flashes".into(), raw.clone(), "--rate".into(), raw]).unwrap_err();
    assert!(error.contains("invalid --rate"), "{error}");
}

// Linux accepts arbitrary bytes in the directory and file names.
#[cfg(target_os = "linux")]
#[test]
fn distinct_frame_names_with_the_same_lossy_text_open_different_images() {
    use std::os::unix::ffi::OsStrExt;
    let dir = std::env::temp_dir()
        .join(format!("testkit-flashes-{}", std::process::id()))
        .with_extension(OsStr::from_bytes(b"\xff"));
    std::fs::create_dir(&dir).unwrap();
    let raw = dir.join(OsStr::from_bytes(b"frame-\xff.png"));
    let unicode = dir.join("frame-\u{fffd}.png");
    assert_eq!(raw.to_string_lossy(), unicode.to_string_lossy());
    Image { width: 1, height: 1, rgba: vec![0; 4] }.write_png(&raw).unwrap();
    Image { width: 2, height: 1, rgba: vec![0; 8] }.write_png(&unicode).unwrap();
    let result = run(vec!["flashes".into(), dir.clone().into_os_string(), "--rate".into(), "2".into()]);
    std::fs::remove_dir_all(dir).unwrap();
    let error = result.unwrap_err();
    assert!(error.contains("a frame of (1, 1) in a sequence of (2, 1)"), "{error}");
}
