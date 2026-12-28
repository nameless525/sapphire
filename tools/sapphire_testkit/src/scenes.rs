//! The golden-image scenes' runner, behind `cargo xtask golden` (spec §9 gate 3; M1 plan §3, open
//! question Q6).
//!
//! The scenes are a document beside their goldens, `tests/golden/scenes.ron` (M4 R1, [`document`]): each a
//! sandbox `--capture` at 640×360, or a size of its own, at a fixed tick, with no window, no focus, and fast
//! enough on CPU rasterizers. The capture's adapter record names the backend family ([`backend_key`]), and the
//! capture is compared with `<golden dir>/<scene>.<family>.png`.
//!
//! - A failing comparison leaves `<scene>.<family>.actual.png` and `.diff.png` (the FLIP error
//!   map) in the output directory, which CI uploads.
//! - A scene with no golden for this family fails in CI (`CI` is set) and is skipped locally.
//!   Its capture is kept as `.actual.png`, ready to commit.
//! - A golden or capture that can't be read or compared (another size, a capture cut short) fails
//!   its scene as an error, naming it and keeping the capture, and the run goes on (review DV-8).
//! - [`Mode::Update`] writes this family's goldens from the captures instead of comparing.
//!
//! Each scene's sandbox writes its output to `<scene>.log` in the output directory and has a
//! deadline (`--scene-timeout`, [`DEFAULT_SCENE_TIMEOUT`]): one that runs past it is killed, fails
//! as timed out with its log's last lines, and the run goes on to the next scene (review BC-008).
//! Every scene's line gives its wall time, and `timings.json` in the output directory lists them
//! all (scene, family, seconds, status), rewritten after each scene so a cancelled run keeps what
//! it had. `--shard` splits the scenes by those times as measured in CI ([`Shard`], review
//! BC-107).
//!
//! A scene draws the desktop cook, a phone tier's too, unless its row says `cook: mobile` (M6 C18): then it
//! draws what a phone ships, whose ASTC textures only Metal samples here. A run on another backend leaves those
//! scenes out and says so, in its log and as `left-out` in `timings.json`, and one that asks for such a scene by
//! name fails. Their lines say `(mobile cook)`, and a run that draws any ends with what they and their cook took.

mod costs;
pub mod document;
pub mod exact;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::Duration;

use sapphire_time::Stopwatch;

use self::costs::{Family, costs};
pub use self::document::{CiSeconds, Cook, SceneListError};
use crate::golden::{self, Image, Thresholds, backend_key};

/// The environment variable the sandbox reads its cooked content from.
pub(crate) const CONTENT_DIR_ENV: &str = "SAPPHIRE_CONTENT_DIR";
/// The environment variable that forces the sandbox's GPU backend (`sapphire_rhi`'s
/// `BACKEND_OVERRIDE_ENV`), which CI's golden jobs set: it says whose costs `--shard` splits by.
const BACKEND_ENV: &str = "SAPPHIRE_GPU_BACKEND";
/// A scene's size unless it gives one: small enough for lavapipe and WARP to render each scene in a few
/// seconds.
const SIZE: &str = "640x360";
/// How long a scene may take unless `--scene-timeout` says otherwise: about seven times the
/// slowest scene on a CPU rasterizer (WARP's `foliage-ground`, about 130 s in CI), since a slow
/// runner must not fail a scene that isn't hung.
pub const DEFAULT_SCENE_TIMEOUT: Duration = Duration::from_secs(900);
/// How many of a failed scene's last log lines its failure quotes.
const LOG_TAIL_LINES: usize = 40;
/// Waiting on a sandbox polls with exponential backoff from [`FIRST_POLL`] to [`MAX_POLL`]: quick
/// scenes end within milliseconds of exiting, and slow ones cost no CPU.
const FIRST_POLL: Duration = Duration::from_millis(1);
const MAX_POLL: Duration = Duration::from_millis(50);

/// A golden scene, as the runner captures it: a row of the document (`tests/golden/scenes.ron`) with its base
/// and its size and tick resolved into one command line.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// The goldens' file stem.
    pub name: String,
    /// Width and height required even when creating or replacing a reference.
    pub dimensions: (u32, u32),
    /// The sandbox's arguments after `--capture <png>`: `--size` and `--capture-ticks` from the row, then its
    /// base's arguments and its own.
    pub args: Vec<String>,
    pub thresholds: Thresholds,
    /// Its CI times on the families `--shard` splits by, once measured.
    pub ci_seconds: Option<CiSeconds>,
    /// Whether it plays in the development sandbox ([`Paths::dev_sandbox`]), the row's `dev: true`.
    pub dev: bool,
    /// The cook it draws ([`Paths::content`] or [`Paths::mobile`]), the row's `cook`.
    pub cook: Cook,
}

impl Scene {
    /// Its name in the run's lines, with the cook it drew when that isn't the desktop's.
    fn label(&self) -> String {
        match self.cook {
            Cook::Desktop => self.name.clone(),
            Cook::Mobile => format!("{} (mobile cook)", self.name),
        }
    }

    /// Whether its command line holds `arg`.
    pub fn has(&self, arg: &str) -> bool {
        self.args.iter().any(|given| given == arg)
    }

    /// The value its command line gives `flag`, the last if it gives it twice, as the sandbox reads it.
    pub fn value(&self, flag: &str) -> Option<&str> {
        self.args.windows(2).rev().find(|pair| pair[0] == flag).map(|pair| pair[1].as_str())
    }
}

/// The scenes of the document in `goldens` ([`document::FILE_NAME`]), in its order.
pub fn scenes(goldens: &Path) -> Result<Vec<Scene>, String> {
    document::read(goldens).map_err(|error| error.to_string())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Compare,
    Update,
}

/// Where the runner finds and puts things.
pub struct Paths {
    /// The sandbox executable: the shipping build, which every scene plays in but those that say `dev: true`.
    pub sandbox: PathBuf,
    /// The development sandbox (`--features dev`), for the scenes that say `dev: true`; a run that selects one
    /// without it stops before any scene ([`needs`] says whether a selection does).
    pub dev_sandbox: Option<PathBuf>,
    /// Cooked desktop content, which every scene draws but those that say `cook: mobile`.
    pub content: PathBuf,
    /// The mobile cook, for the scenes that say `cook: mobile`; as with [`Paths::dev_sandbox`], a run that
    /// selects one without it stops before any scene.
    pub mobile: Option<MobileContent>,
    /// `tests/golden`.
    pub goldens: PathBuf,
    /// Captures, actuals, diffs, the scenes' logs and `timings.json`; emptied first. Its tree
    /// must be disjoint from all inputs, including existing symlink aliases.
    pub out: PathBuf,
}

/// The mobile cook, as a run is handed it.
#[derive(Clone, Debug, PartialEq)]
pub struct MobileContent {
    pub dir: PathBuf,
    /// How long cooking it took the run's caller, for the run's last line.
    pub cook: Option<Duration>,
}

/// Which scenes a run renders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection<'a> {
    All,
    /// One scene, by name.
    Scene(&'a str),
    /// One of several slices of the list, so CI can split a backend's scenes across runners.
    Shard(Shard),
}

/// Slice `index` of `count` (from 1), split by what the scenes cost on the run's backend family
/// (review BC-107): costliest first, each scene joins the slice with the least so far, and each
/// slice keeps the list's order. On lavapipe and WARP a scene takes from under a second to two
/// minutes, so dealing the scenes out in turn, as the runner did before, left one of lavapipe's two
/// slices taking 10.4 minutes against the other's 3.7 to 7.
///
/// The costs are the CI times of the family that `SAPPHIRE_GPU_BACKEND` forces (`vulkan`
/// lavapipe's, `dx12` WARP's): each scene's `ci_seconds` in the document. Without them (another backend, or a
/// local run that forces none) every scene costs the same, which deals them out in turn. The split
/// depends on nothing else, so each of a family's runners computes the same one.
///
/// The scenes that draw the mobile cook (M6 C18) all go to the last slice, whatever the count, so CI cooks it on
/// one runner, and the others are split as if they weren't in the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shard {
    pub index: usize,
    pub count: usize,
}

impl std::str::FromStr for Shard {
    type Err = String;

    /// Parses `<index>/<count>`, such as `2/4`.
    fn from_str(text: &str) -> Result<Self, String> {
        let invalid = || format!("invalid shard {text:?}: expected <index>/<count> from 1, such as 2/4");
        let (index, count) = text.split_once('/').ok_or_else(invalid)?;
        let index = index.parse::<usize>().map_err(|_| invalid())?;
        let count = count.parse::<usize>().map_err(|_| invalid())?;
        if index == 0 || index > count {
            return Err(invalid());
        }
        Ok(Shard { index, count })
    }
}

/// Which of `count` slices (from 0) each scene goes to, by position, given each scene's cost:
/// costliest first (equal costs in list order), each to the slice with the least cost so far (the
/// first of equals). Equal costs deal the scenes out in turn. `.github/scripts/golden_shards.py` deals the same
/// way, to hold CI's shard counts to the table and to refresh the table's times from CI's logs (M6 X7).
fn split(costs: &[u32], count: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..costs.len()).collect();
    order.sort_by_key(|&position| (std::cmp::Reverse(costs[position]), position));
    let mut loads = vec![0_u64; count];
    let mut slices = vec![0; costs.len()];
    for position in order {
        let lightest = (0..count).min_by_key(|&slice| (loads[slice], slice)).expect("a shard count from 1");
        loads[lightest] += u64::from(costs[position]);
        slices[position] = lightest;
    }
    slices
}

/// Runs the selected scenes and returns one message per failure (empty: all passed). Each scene
/// gets `timeout` (`--scene-timeout`; [`DEFAULT_SCENE_TIMEOUT`]).
pub fn run(
    paths: &Paths,
    mode: Mode,
    selection: Selection<'_>,
    timeout: Duration,
) -> Result<Vec<String>, String> {
    let scenes = scenes(&paths.goldens)?;
    let adapter = Adapter::of_this_run();
    let selected = select(&scenes, selection, adapter)?;
    let failures = capture_selected(paths, mode, &selected, timeout)?;
    if mode == Mode::Update && adapter.mobile_cook && failures.is_empty() {
        for name in left_to_retake(&scenes, &selected) {
            eprintln!("{name} draws this frame on the mobile cook: judge it and re-take it too");
        }
    }
    Ok(failures)
}

fn capture_selected(
    paths: &Paths,
    mode: Mode,
    selected: &Selected<'_>,
    timeout: Duration,
) -> Result<Vec<String>, String> {
    if paths.dev_sandbox.is_none()
        && let Some(scene) = selected.drawn.iter().find(|scene| scene.dev)
    {
        return Err(format!("{} plays in the development sandbox: pass --dev-sandbox <exe>", scene.name));
    }
    if paths.mobile.is_none()
        && let Some(scene) = selected.drawn.iter().find(|scene| scene.cook == Cook::Mobile)
    {
        return Err(format!("{} draws the mobile cook: pass --mobile-content <dir>", scene.name));
    }
    if let Some(mobile) = &paths.mobile {
        check_mobile_cook(&mobile.dir)?;
    }
    let sandbox = |scene: &Scene| {
        let mut command = Command::new(sandbox_for(paths, scene));
        command.env(CONTENT_DIR_ENV, content_for(paths, scene));
        command
    };
    run_scenes(selected, paths, mode, timeout, &sandbox)
}

/// The scenes that draw the mobile cook, aren't in `updated` and draw the frame of one that is (the same command
/// line): a golden re-taken without them leaves a pair that shows two commits, not two cooks.
fn left_to_retake<'s>(scenes: &'s [Scene], updated: &Selected<'_>) -> Vec<&'s str> {
    let drawn = |scene: &Scene| updated.drawn.iter().any(|drawn| drawn.name == scene.name);
    scenes
        .iter()
        .filter(|scene| scene.cook == Cook::Mobile && !drawn(scene))
        .filter(|scene| updated.drawn.iter().any(|drawn| drawn.args == scene.args))
        .map(|scene| scene.name.as_str())
        .collect()
}

/// Refuses a `--mobile-content` that isn't the mobile cook: a Mac draws the desktop's as readily, and the scenes
/// would show the wrong one without a word. The release manifest every cook writes names its cook, after 36 bytes
/// and its keys (the layout in `sapphire_assets::manifest`, too much to depend on for one word).
fn check_mobile_cook(dir: &Path) -> Result<(), String> {
    let path = dir.join("release.smanifest");
    let bytes = fs::read(&path).map_err(|e| io_error("failed to read", &path, e))?;
    // Only formats 1 and 2 have this header. They differ after the cook name.
    let cook = match bytes.as_slice() {
        [b'S', b'M', b'A', b'N', 1 | 2, 0, 0, 0, ..] if bytes.len() >= 36 && bytes[28] <= 4 => {
            let start = 36 + 32 * usize::from(bytes[28]);
            bytes.get(start..start + usize::from(bytes[29]))
        }
        _ => None,
    };
    match cook {
        Some(b"mobile") => Ok(()),
        _ => Err(format!(
            "--mobile-content {} isn't the mobile cook: its manifest doesn't say so",
            dir.display()
        )),
    }
}

/// The sandbox `scene` plays in: the development one for a scene that says `dev: true`, the shipping one for every
/// other, so the goldens prove what ships. [`run`] refuses a dev scene before this with no development sandbox.
fn sandbox_for<'p>(paths: &'p Paths, scene: &Scene) -> &'p Path {
    match (&paths.dev_sandbox, scene.dev) {
        (Some(dev), true) => dev,
        _ => &paths.sandbox,
    }
}

/// The cook `scene` draws, as [`sandbox_for`] is its sandbox.
fn content_for<'p>(paths: &'p Paths, scene: &Scene) -> &'p Path {
    match (&paths.mobile, scene.cook) {
        (Some(mobile), Cook::Mobile) => &mobile.dir,
        _ => &paths.content,
    }
}

/// What a selection's scenes need beside the shipping sandbox and the desktop cook.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    /// The development sandbox ([`Paths::dev_sandbox`]).
    pub dev_sandbox: bool,
    /// The mobile cook ([`Paths::mobile`]).
    pub mobile_content: bool,
}

/// What the scenes `selection` picks from the document in `goldens` need, with the shards split and the scenes
/// left out as [`run`] does: what `cargo xtask golden` asks before building or cooking it.
pub fn needs(goldens: &Path, selection: Selection<'_>) -> Result<Needs, String> {
    needs_on(goldens, selection, Adapter::of_this_run())
}

fn needs_on(goldens: &Path, selection: Selection<'_>, adapter: Adapter) -> Result<Needs, String> {
    let scenes = scenes(goldens)?;
    Ok(requirements(&select(&scenes, selection, adapter)?))
}

fn requirements(selected: &Selected<'_>) -> Needs {
    let drawn = &selected.drawn;
    Needs {
        dev_sandbox: drawn.iter().any(|scene| scene.dev),
        mobile_content: drawn.iter().any(|scene| scene.cook == Cook::Mobile),
    }
}

/// What picking a run's scenes depends on about where it draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Adapter {
    /// Whose CI times split the shards.
    family: Option<Family>,
    /// Whether it draws the mobile cook, whose textures are ASTC: Metal on Apple silicon samples it, and neither
    /// lavapipe nor WARP does.
    mobile_cook: bool,
}

impl Adapter {
    fn of_this_run() -> Self {
        Self::new(std::env::var(BACKEND_ENV).ok().as_deref(), std::env::consts::OS)
    }

    /// From the backend the run forces, if it does, and the host it runs on, which picks one otherwise: Metal on a
    /// Mac alone.
    fn new(backend: Option<&str>, os: &str) -> Self {
        let backend = backend.map(str::trim).filter(|backend| !backend.is_empty());
        let metal = match backend {
            Some(backend) => ["metal", "mtl"].iter().any(|name| backend.eq_ignore_ascii_case(name)),
            None => os == "macos",
        };
        Self { family: backend.and_then(Family::from_backend), mobile_cook: metal }
    }
}

/// The scenes a run draws, and those it was asked for and can't, each in the document's order.
#[derive(Debug, Default)]
struct Selected<'s> {
    drawn: Vec<&'s Scene>,
    left_out: Vec<&'s Scene>,
}

/// The scenes `selection` names, in their order.
fn select<'s>(
    scenes: &'s [Scene],
    selection: Selection<'_>,
    adapter: Adapter,
) -> Result<Selected<'s>, String> {
    // Those the run's adapter can't draw, taken out of `picked`.
    let split_off = |picked: Vec<&'s Scene>| {
        let (drawn, left_out) =
            picked.into_iter().partition(|scene| adapter.mobile_cook || scene.cook == Cook::Desktop);
        Selected { drawn, left_out }
    };
    match selection {
        Selection::All => Ok(split_off(scenes.iter().collect())),
        Selection::Scene(name) => match scenes.iter().find(|scene| scene.name == name) {
            // Asked for by name, it's the whole run: leaving it out would read as a pass.
            Some(scene) if scene.cook == Cook::Mobile && !adapter.mobile_cook => {
                Err(format!("{name} {CANT_DRAW_MOBILE}"))
            }
            Some(scene) => Ok(split_off(vec![scene])),
            None => {
                let names: Vec<&str> = scenes.iter().map(|scene| scene.name.as_str()).collect();
                Err(format!("no golden scene named {name:?}; scenes: {}", names.join(", ")))
            }
        },
        Selection::Shard(shard) => {
            let family = adapter.family;
            let dealt: Vec<&Scene> = scenes.iter().filter(|scene| scene.cook == Cook::Desktop).collect();
            let costs = costs(&dealt, family);
            let slices = split(&costs, shard.count);
            let held: Vec<usize> =
                (0..dealt.len()).filter(|&position| slices[position] == shard.index - 1).collect();
            if held.is_empty() {
                return Err(format!(
                    "shard {}/{} holds none of the {} scenes",
                    shard.index,
                    shard.count,
                    dealt.len()
                ));
            }
            let (index, count, total) = (shard.index, shard.count, dealt.len());
            match family {
                Some(family) => {
                    let minutes = |tenths: u64| tenths as f64 / 600.0;
                    let ours: u64 = held.iter().map(|&position| u64::from(costs[position])).sum();
                    let all: u64 = costs.iter().copied().map(u64::from).sum();
                    eprintln!(
                        "shard {index}/{count}: {} of {total} scenes, split by {}'s CI times: about {:.1} of their {:.1} \
                         minutes",
                        held.len(),
                        family.name(),
                        minutes(ours),
                        minutes(all)
                    );
                }
                None => eprintln!(
                    "shard {index}/{count}: {} of {total} scenes, dealt out in turn ({BACKEND_ENV} names no family with \
                     CI times)",
                    held.len()
                ),
            }
            let mobile = scenes.len() - dealt.len();
            if index == count && mobile > 0 && adapter.mobile_cook {
                eprintln!(
                    "shard {index}/{count}: and the {mobile} that draw the mobile cook, which the last shard takes"
                );
            }
            // The list's order: the slices are in the order of the scenes dealt out.
            let mut slices = slices.into_iter();
            let picked = scenes.iter().filter(|scene| match scene.cook {
                Cook::Desktop => slices.next() == Some(index - 1),
                Cook::Mobile => index == count,
            });
            Ok(split_off(picked.collect()))
        }
    }
}

/// How a scene ended, as `timings.json` records it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Status {
    /// Within its gates.
    Ok,
    /// Its golden written (`--update`).
    Updated,
    /// No golden for its family: a failure in CI, skipped locally.
    NoGolden,
    /// Outside its gates.
    Failed,
    /// The sandbox failed or left no adapter record, or its capture or golden can't be read or
    /// compared.
    Error,
    /// Killed at its deadline.
    TimedOut,
    /// Never started: it draws the mobile cook, and the run's adapter can't.
    LeftOut,
}

impl Status {
    fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Updated => "updated",
            Self::NoGolden => "no-golden",
            Self::Failed => "failed",
            Self::Error => "error",
            Self::TimedOut => "timed-out",
            Self::LeftOut => "left-out",
        }
    }
}

/// One scene's result.
struct Outcome {
    status: Status,
    /// Its backend family, when its sandbox wrote an adapter record.
    family: Option<String>,
    failure: Option<String>,
}

/// One scene's entry in `timings.json`.
struct Timing {
    scene: String,
    cook: Cook,
    family: Option<String>,
    seconds: f64,
    status: Status,
}

/// Runs `selected` with the sandbox `sandbox` starts for each (its program and environment; the
/// capture's arguments are added here).
fn run_scenes(
    selected: &Selected<'_>,
    paths: &Paths,
    mode: Mode,
    timeout: Duration,
    sandbox: &dyn Fn(&Scene) -> Command,
) -> Result<Vec<String>, String> {
    let mut inputs = vec![paths.goldens.as_path(), &paths.content, &paths.sandbox];
    inputs.extend(paths.dev_sandbox.as_deref());
    inputs.extend(paths.mobile.as_ref().map(|mobile| mobile.dir.as_path()));
    crate::output_paths::disjoint(&paths.out, &inputs)?;
    if paths.out.exists() {
        fs::remove_dir_all(&paths.out).map_err(|e| io_error("failed to empty", &paths.out, e))?;
    }
    fs::create_dir_all(&paths.out).map_err(|e| io_error("failed to create", &paths.out, e))?;
    let in_ci = std::env::var_os("CI").is_some();
    let timings_path = paths.out.join("timings.json");

    let run_clock = Stopwatch::start();
    let mut failures = Vec::new();
    let mut timings = Vec::with_capacity(selected.left_out.len() + selected.drawn.len());
    for scene in &selected.left_out {
        eprintln!("{:<8} {}: {CANT_DRAW_MOBILE}", Status::LeftOut.name(), scene.label());
        timings.push(Timing {
            scene: scene.name.clone(),
            cook: scene.cook,
            family: None,
            seconds: 0.0,
            status: Status::LeftOut,
        });
    }
    write_timings(&timings_path, &timings)?;
    for &scene in &selected.drawn {
        let clock = Stopwatch::start();
        let outcome = run_scene(scene, paths, mode, timeout, in_ci, sandbox, &clock)?;
        failures.extend(outcome.failure);
        timings.push(Timing {
            scene: scene.name.clone(),
            cook: scene.cook,
            family: outcome.family,
            seconds: clock.elapsed().as_secs_f64(),
            status: outcome.status,
        });
        write_timings(&timings_path, &timings)?;
    }
    eprintln!(
        "{} scene(s) in {:.1} min{}; their times are in {}",
        selected.drawn.len(),
        run_clock.elapsed().as_secs_f64() / 60.0,
        match selected.left_out.len() {
            0 => String::new(),
            count => format!(", and {count} left out, which draw the mobile cook"),
        },
        timings_path.display()
    );
    if let Some(line) = mobile_cook_cost(&timings, paths.mobile.as_ref().and_then(|mobile| mobile.cook)) {
        eprintln!("{line}");
    }
    Ok(failures)
}

/// Why a run on another backend than Metal leaves a scene out.
const CANT_DRAW_MOBILE: &str =
    "draws the mobile cook, whose ASTC textures lavapipe and WARP can't sample: only a Metal run draws it";

/// What the mobile cook cost a run, so whoever adds a scene that draws it knows the price (M6 C18): its scenes'
/// time, and the cook's own if the run's caller gave it. `None` if the run drew none.
fn mobile_cook_cost(timings: &[Timing], cook: Option<Duration>) -> Option<String> {
    let drawn: Vec<f64> = timings
        .iter()
        .filter(|timing| timing.cook == Cook::Mobile && timing.status != Status::LeftOut)
        .map(|timing| timing.seconds)
        .collect();
    if drawn.is_empty() {
        return None;
    }
    let scenes = drawn.iter().sum::<f64>() / 60.0;
    let mut line = format!("the mobile cook: {} scene(s) in {scenes:.1} min", drawn.len());
    if let Some(cook) = cook {
        let cook = cook.as_secs_f64() / 60.0;
        let _ = write!(line, " after cooking it in {cook:.1}, {:.1} min of this run", scenes + cook);
    }
    Some(line)
}

/// What the sandbox is given for an argument of a scene. A path under `tests/`, such as a committed
/// replay's, is found from the goldens, which sit there too, wherever the run was started from.
fn scene_arg(arg: &str, paths: &Paths) -> OsString {
    match (arg.strip_prefix("tests/"), paths.goldens.parent()) {
        (Some(path), Some(tests)) => tests.join(path).into_os_string(),
        _ => arg.into(),
    }
}

/// Renders `scene` and checks it, printing one line with its time. `Err` stops the whole run: the
/// sandbox can't be started, or the output can't be written. A scene that fails is an [`Outcome`].
fn run_scene(
    scene: &Scene,
    paths: &Paths,
    mode: Mode,
    timeout: Duration,
    in_ci: bool,
    sandbox: &dyn Fn(&Scene) -> Command,
    clock: &Stopwatch,
) -> Result<Outcome, String> {
    let seconds = || clock.elapsed().as_secs_f64();
    let capture = paths.out.join(format!("{}.png", scene.name));
    let log = paths.out.join(format!("{}.log", scene.name));
    let mut command = sandbox(scene);
    // The capture's final pipeline count is part of the gate, even under a quiet parent filter.
    command.env("SAPPHIRE_LOG", "info").env_remove("SAPPHIRE_CAPTURE_SEQUENCE");
    command.arg("--capture").arg(&capture);
    command.args(scene.args.iter().map(|arg| scene_arg(arg, paths)));
    let exit = run_with_deadline(&mut command, &log, timeout)
        .map_err(|e| format!("failed to run the sandbox for {} ({}): {e}", scene.name, log.display()))?;
    let error = |status: Status, family: Option<String>, what: String| {
        eprintln!("{:<8} {}: {what} (log: {})", status.name(), scene.label(), log.display());
        Outcome {
            status,
            family,
            failure: Some(format!(
                "{}: {what}; its log, {}, ends:\n{}",
                scene.label(),
                log.display(),
                log_tail(&log)
            )),
        }
    };
    let Some(exit) = exit else {
        return Ok(error(Status::TimedOut, None, format!("timed out after {} s", timeout.as_secs())));
    };
    if !exit.success() {
        let family = backend_family(&capture).ok();
        return Ok(error(
            Status::Error,
            family,
            format!("the sandbox failed ({exit}) after {:.1} s", seconds()),
        ));
    }
    let family = match backend_family(&capture) {
        Ok(family) => family,
        Err(message) => return Ok(error(Status::Error, None, message)),
    };
    let text = match fs::read_to_string(&log) {
        Ok(text) => text,
        Err(e) => return Ok(error(Status::Error, Some(family), io_error("failed to read", &log, e))),
    };
    if let Some(builds) = frame_builds(&text, scene) {
        return Ok(error(Status::Error, Some(family), builds));
    }
    let outcome =
        |status: Status, failure: Option<String>| Outcome { status, family: Some(family.clone()), failure };
    let golden_path = paths.goldens.join(format!("{}.{family}.png", scene.name));
    let kept = paths.out.join(format!("{}.{family}.actual.png", scene.name));
    let keep = || fs::copy(&capture, &kept).map(drop).map_err(|e| io_error("failed to write", &kept, e));
    // This scene's failure, not the run's: a golden of another size, a capture cut short.
    let unreadable = |why: golden::GoldenError| -> Result<Outcome, String> {
        let what = if matches!(&why, golden::GoldenError::Io { path, .. } if path == &capture) {
            // The original is still in the output folder. Trying to copy an inaccessible file
            // would turn this scene's error into a runner error.
            why.to_string()
        } else if capture.is_file() {
            keep()?;
            format!("{why}; the capture is at {}", kept.display())
        } else {
            why.to_string()
        };
        Ok(error(Status::Error, Some(family.clone()), what))
    };

    let actual = match Image::read_png(&capture) {
        Ok(image) => image,
        Err(why) => return unreadable(why),
    };
    if (actual.width, actual.height) != scene.dimensions {
        keep()?;
        return Ok(error(
            Status::Error,
            Some(family),
            format!(
                "scene requires {:?}, got {}x{}. The capture is at {}",
                scene.dimensions,
                actual.width,
                actual.height,
                kept.display()
            ),
        ));
    }
    if mode == Mode::Update {
        fs::create_dir_all(&paths.goldens).map_err(|e| io_error("failed to create", &paths.goldens, e))?;
        fs::copy(&capture, &golden_path).map_err(|e| io_error("failed to write", &golden_path, e))?;
        eprintln!("updated  {} {:.1} s", golden_path.display(), seconds());
        return Ok(outcome(Status::Updated, None));
    }
    if !golden_path.is_file() {
        keep()?;
        let message = format!(
            "{} [{family}] {:.1} s: no golden yet; the capture is at {} (`cargo xtask golden --update` adds it)",
            scene.label(),
            seconds(),
            kept.display()
        );
        eprintln!("{:<8} {message}", if in_ci { "failed" } else { "skipped" });
        return Ok(outcome(Status::NoGolden, in_ci.then_some(message)));
    }

    let compared =
        Image::read_png(&golden_path).and_then(|golden| golden::compare(&golden, &actual, &scene.thresholds));
    let comparison = match compared {
        Ok(comparison) => comparison,
        Err(why) => return unreadable(why),
    };
    let summary = format!(
        "{} [{family}] {:.1} s: mean {:.4} (≤ {}), p{} {:.4} (≤ {}), worst tile {:.4} (≤ {}), max {:.3}",
        scene.label(),
        seconds(),
        comparison.mean,
        scene.thresholds.mean,
        comparison.percentile,
        comparison.percentile_value,
        scene.thresholds.percentile_max,
        comparison.worst_tile,
        scene.thresholds.tile_max,
        comparison.max,
    );
    if comparison.passes(&scene.thresholds) {
        eprintln!("ok       {summary}");
        return Ok(outcome(Status::Ok, None));
    }
    keep()?;
    let diff = paths.out.join(format!("{}.{family}.diff.png", scene.name));
    comparison.error_map.write_png(&diff).map_err(|e| e.to_string())?;
    eprintln!("failed   {summary}");
    Ok(outcome(Status::Failed, Some(format!("{summary}\n    see {} and {}", kept.display(), diff.display()))))
}

/// Runs `command` with its output going to a new file at `log`, for at most `timeout`: the exit
/// status, or `None` once a command that ran out of time has been killed and reaped.
///
/// A file, not a pipe: the sandbox's crash monitor inherits its output, so a pipe would stay open
/// after the sandbox had gone, and an undrained one stalls the sandbox once it fills (64 KiB on
/// Linux). Only the sandbox is killed: its crash monitor exits when its lifeline, a pipe only the
/// sandbox holds, closes (`sapphire_crash`). A kill is `SIGKILL` (`TerminateProcess` on Windows),
/// so a hung sandbox leaves no minidump; std has no portable way to send `SIGABRT` first.
pub(crate) fn run_with_deadline(
    command: &mut Command,
    log: &Path,
    timeout: Duration,
) -> io::Result<Option<ExitStatus>> {
    let stdout = File::create(log)?;
    let stderr = stdout.try_clone()?;
    run_redirected(command.stdout(stdout).stderr(stderr), timeout, || false)
}

/// Poll a command whose output goes to files, stopping early if its measurement window closes.
pub(crate) fn run_redirected(
    command: &mut Command,
    timeout: Duration,
    ended: impl Fn() -> bool,
) -> io::Result<Option<ExitStatus>> {
    let mut child = command.stdin(Stdio::null()).spawn()?;
    let waited = wait_with_deadline(&mut child, timeout, ended);
    if waited.is_err() {
        // Never leave it running.
        let _ = child.kill();
        let _ = child.wait();
    }
    waited
}

fn wait_with_deadline(
    child: &mut Child,
    timeout: Duration,
    ended: impl Fn() -> bool,
) -> io::Result<Option<ExitStatus>> {
    let clock = Stopwatch::start();
    let mut delay = FIRST_POLL;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        let elapsed = clock.elapsed();
        if elapsed >= timeout || ended() {
            // An error means it exited meanwhile; the wait reaps it either way.
            let _ = child.kill();
            child.wait()?;
            return Ok(None);
        }
        std::thread::sleep(delay.min(timeout - elapsed));
        delay = (delay * 2).min(MAX_POLL);
    }
}

/// What a scene's frames built that its load didn't declare (M3 K1), from its final capture line:
/// `None` if nothing, or if the scene shows a debug view. A capture counts what its load builds as prewarmed, so
/// a first use there is a frame's, which a game's frame would stall on: the load's inventory, or what the scene
/// declares, should list it. A debug view alone builds in its frame: it copies what that frame draws into its own
/// target, and no load declares a view a tool turns on. The colour-vision view is declared when it's on (M4 H3),
/// so a scene with it builds nothing in its frames either.
fn frame_builds(log: &str, scene: &Scene) -> Option<String> {
    if scene.value("--debug-view").is_some_and(|view| view != "off") {
        return None;
    }
    let message = if scene.has("--game") { "the game captured" } else { "captured frame" };
    let count = log
        .lines()
        .rfind(|line| line.contains(message))
        .and_then(|line| line.rsplit_once(" first_use="))
        .and_then(|(_, rest)| rest.split_ascii_whitespace().next())
        .and_then(|value| value.parse::<u32>().ok());
    let Some(count) = count else {
        return Some(format!("missing or invalid first_use in the final `{message}` log line"));
    };
    (count > 0).then(|| {
        format!(
            "its frames built {count} pipelines its load didn't declare; its log's \"built on first use\" lines \
             name them"
        )
    })
}

/// The last [`LOG_TAIL_LINES`] lines of a scene's log, indented, for its failure.
pub(crate) fn log_tail(path: &Path) -> String {
    const MAX_BYTES: u64 = 16 * 1024;
    let read = || -> io::Result<String> {
        let mut file = File::open(path)?;
        let start = file.metadata()?.len().saturating_sub(MAX_BYTES);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        // A read from the middle starts inside a line.
        let lines: Vec<&str> = text.lines().skip(usize::from(start > 0)).collect();
        let first = lines.len().saturating_sub(LOG_TAIL_LINES);
        Ok(lines[first..].iter().fold(String::new(), |mut tail, line| {
            let _ = writeln!(tail, "    {line}");
            tail
        }))
    };
    match read() {
        Ok(tail) if tail.is_empty() => "    (the log is empty)\n".to_owned(),
        Ok(tail) => tail,
        Err(error) => format!("    (the log can't be read: {error})\n"),
    }
}

/// Writes every scene's time so far as a JSON array of `{scene, cook, family, seconds, status}`. A run
/// renders every scene on one backend, so a scene that left no adapter record (it timed out, say)
/// takes the family the others named; a scene left out was drawn on none.
fn write_timings(path: &Path, timings: &[Timing]) -> Result<(), String> {
    let run_family = timings.iter().find_map(|timing| timing.family.as_deref());
    let mut json = String::from("[\n");
    for (i, timing) in timings.iter().enumerate() {
        let run_family = run_family.filter(|_| timing.status != Status::LeftOut);
        let family = timing.family.as_deref().or(run_family).map_or_else(|| "null".to_owned(), json_string);
        let cook = match timing.cook {
            Cook::Desktop => "desktop",
            Cook::Mobile => "mobile",
        };
        let comma = if i + 1 < timings.len() { "," } else { "" };
        let _ = writeln!(
            json,
            "  {{\"scene\": {}, \"cook\": \"{cook}\", \"family\": {family}, \"seconds\": {:.3}, \
             \"status\": \"{}\"}}{comma}",
            json_string(&timing.scene),
            timing.seconds,
            timing.status.name()
        );
    }
    json.push_str("]\n");
    fs::write(path, json).map_err(|e| io_error("failed to write", path, e))
}

/// `text` as a JSON string.
fn json_string(text: &str) -> String {
    let mut json = String::with_capacity(text.len() + 2);
    json.push('"');
    for c in text.chars() {
        match c {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(json, "\\u{:04x}", u32::from(c));
            }
            c => json.push(c),
        }
    }
    json.push('"');
    json
}

fn io_error(what: &str, path: &Path, error: io::Error) -> String {
    format!("{what} {}: {error}", path.display())
}

/// The backend family of a capture, from the `<capture>.adapter.txt` the sandbox writes.
fn backend_family(capture: &Path) -> Result<String, String> {
    let path = capture.with_extension("adapter.txt");
    let text = fs::read_to_string(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    let field = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
            .ok_or_else(|| format!("{} has no `{key}=` line", path.display()))
    };
    Ok(backend_key(field("backend")?, field("adapter")?))
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// The committed goldens and their document.
    fn goldens() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/golden")
    }

    /// The committed document's scenes.
    fn committed_scenes() -> Vec<Scene> {
        scenes(&goldens()).unwrap()
    }

    /// A scene of `args` alone, with no CI times, for the runner's own tests.
    pub(super) fn scene(name: &str, args: &[&str]) -> Scene {
        Scene {
            name: name.to_owned(),
            dimensions: (FAKE_SIDE, FAKE_SIDE),
            args: args.iter().map(|&arg| arg.to_owned()).collect(),
            thresholds: Thresholds::default(),
            ci_seconds: None,
            dev: false,
            cook: Cook::Desktop,
        }
    }

    /// CI's Metal job, and its lavapipe and WARP ones.
    const METAL: Adapter = Adapter { family: None, mobile_cook: true };
    const LAVAPIPE: Adapter = Adapter { family: Some(Family::Lavapipe), mobile_cook: false };
    const WARP: Adapter = Adapter { family: Some(Family::Warp), mobile_cook: false };

    /// The families with committed goldens.
    const GOLDEN_FAMILIES: [&str; 3] = ["metal", "vulkan-lavapipe", "dx12-warp"];

    /// The stateless motes' pair (M6 N8b, exit test 14): drawn a frame each tick and a frame each second tick to
    /// the same tick, their Metal goldens are the same bytes, since nothing of a stateless particle is kept between
    /// frames. The exact exit run also checks both live captures against each other.
    #[test]
    fn the_stateless_pair_is_the_same_bytes() {
        let read = |name: &str| {
            let path = goldens().join(format!("{name}.metal.png"));
            fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        };
        assert!(
            read("vfx-stateless-sixty") == read("vfx-stateless-thirty"),
            "the stateless pair's Metal goldens differ: capture both again (`cargo xtask golden --update --scene ...`)"
        );
    }

    /// A zone's ambient fireflies' pair (M6 V9): the proving ground's own, a world stateless effect laid about the
    /// eye, drawn a frame each tick and a frame each second tick to the same tick, the same bytes, as the stateless
    /// pair are.
    #[test]
    fn the_ambient_pair_is_the_same_bytes() {
        let read = |name: &str| {
            let path = goldens().join(format!("{name}.metal.png"));
            fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        };
        assert!(
            read("ambient-fireflies-sixty") == read("ambient-fireflies-thirty"),
            "the ambient pair's Metal goldens differ: capture both again (`cargo xtask golden --update --scene ...`)"
        );
    }

    /// The moving blizzard's pair (M6 Y5): the camera walking the district, drawn a frame each tick and a frame
    /// each second tick to the same tick, their Metal goldens are the same bytes, since every flake is a closed
    /// form of its slot, the world's clock and the eye (the far sheets' phases, summed on the CPU, are a closed
    /// form in steady weather, and fogged away here: their unit test holds them).
    #[test]
    fn the_moving_blizzard_pair_is_the_same_bytes() {
        let read = |name: &str| {
            let path = goldens().join(format!("{name}.metal.png"));
            fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        };
        assert!(
            read("weather-blizzard-walk-sixty") == read("weather-blizzard-walk-thirty"),
            "the moving blizzard's Metal goldens differ: capture both again (`cargo xtask golden --update --scene ...`)"
        );
    }

    #[test]
    fn the_document_holds_every_golden_and_nothing_else() {
        // It reads, which refuses a name given twice or a field it doesn't know (`document`'s tests). Each scene
        // has its Metal golden, and once it has lavapipe's and WARP's, which come from its first CI run, the CI
        // times that run measured. Every other file here is a scene's golden.
        let scenes = committed_scenes();
        let dir = goldens();
        for scene in &scenes {
            let has = |family: &str| dir.join(format!("{}.{family}.png", scene.name)).is_file();
            assert!(
                has("metal"),
                "{0} has no Metal golden: `cargo xtask golden --update --scene {0}`",
                scene.name
            );
            if scene.cook == Cook::Mobile {
                assert!(
                    !has("vulkan-lavapipe") && !has("dx12-warp"),
                    "{} draws the mobile cook, which only Metal does",
                    scene.name
                );
            }
            if has("vulkan-lavapipe") && has("dx12-warp") {
                assert!(
                    scene.ci_seconds.is_some(),
                    "{} has lavapipe's and WARP's goldens but not their CI times: take its `ci_seconds` from the \
                     `timings.json` of the run they came from",
                    scene.name
                );
            }
        }
        let mut strays = Vec::new();
        for entry in fs::read_dir(&dir).unwrap() {
            let file = entry.unwrap().file_name().into_string().unwrap();
            let golden = file.strip_suffix(".png").and_then(|stem| stem.rsplit_once('.')).is_some_and(
                |(name, family)| {
                    GOLDEN_FAMILIES.contains(&family) && scenes.iter().any(|scene| scene.name == name)
                },
            );
            if !golden && file != document::FILE_NAME {
                strays.push(file);
            }
        }
        assert!(strays.is_empty(), "files in tests/golden that are no scene's golden: {strays:?}");
    }

    #[test]
    fn a_frame_s_first_use_fails_a_scene_unless_it_shows_a_debug_view() {
        let line = |count: u32| {
            format!(
                "INFO sapphire::sandbox: captured frame path=x.png ticks=90 prewarmed=40 first_use={count}\n"
            )
        };
        let plain = scene("plain", &["--capture-ticks", "90"]);
        let viewed = scene("viewed", &["--debug-view", "wireframe"]);
        assert_eq!(frame_builds(&line(0), &plain), None);
        assert!(frame_builds(&line(3), &plain).is_some_and(|why| why.contains("built 3 pipelines")));
        assert_eq!(frame_builds(&line(3), &viewed), None, "a debug view builds in its frame");
        let seen = scene("seen", &["--color-vision", "deuteranopia"]);
        assert!(frame_builds(&line(1), &seen).is_some(), "the colour-vision view is declared");
        for bad in ["", "captured frame", "captured frame first_use=", "captured frame first_use=?"] {
            assert!(frame_builds(bad, &plain).is_some());
            assert!(frame_builds(bad, &seen).is_some());
            assert_eq!(frame_builds(bad, &viewed), None);
        }
        let game = scene("game", &["--game", "title"]);
        let log =
            "prewarmed=173 first_use=0\na frame built what the load didn't first_uses=3\nthe game captured";
        assert!(frame_builds(log, &game).is_some());
        assert!(frame_builds(&format!("{log} first_use=3"), &game).unwrap().contains("built 3"));
        assert_eq!(frame_builds("the game captured first_use=0", &game), None);
    }

    #[test]
    fn shards_parse_from_one() {
        assert_eq!("2/4".parse(), Ok(Shard { index: 2, count: 4 }));
        assert_eq!("1/1".parse(), Ok(Shard { index: 1, count: 1 }));
        for invalid in ["0/4", "5/4", "1/0", "2", "a/4", "2/b", "", "/", "-1/4"] {
            assert!(invalid.parse::<Shard>().is_err(), "{invalid:?} parsed");
        }
    }

    /// The shard counts CI runs (lavapipe 14, WARP 22, Metal 2), one, and a few more.
    const SHARD_COUNTS: [usize; 15] = [1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22];

    /// `.github/scripts/golden_shards.py` deals as `split` does, to check the workflow's shard counts against the
    /// table without a build (M6 X7): its test holds the same costs to the same slices.
    #[test]
    fn split_deals_costliest_first_to_the_lightest_shard() {
        assert_eq!(split(&[30, 10, 50, 10, 20, 20, 40, 5], 3), [2, 0, 0, 2, 2, 1, 1, 0]);
        assert_eq!(split(&[1, 1, 1, 1, 1], 2), [0, 1, 0, 1, 0], "equal costs deal in turn");
    }
    const ADAPTERS: [Adapter; 3] = [METAL, LAVAPIPE, WARP];

    /// Each shard's scenes, by name, as `select` picks them for an adapter to draw.
    fn shards(scenes: &[Scene], count: usize, adapter: Adapter) -> Vec<Vec<&str>> {
        (1..=count)
            .map(|index| {
                let held =
                    select(scenes, Selection::Shard(Shard { index, count }), adapter).unwrap_or_default();
                held.drawn.iter().map(|scene| scene.name.as_str()).collect()
            })
            .collect()
    }

    #[test]
    fn shards_hold_every_scene_once_in_order() {
        let scenes = committed_scenes();
        for adapter in ADAPTERS {
            let names: Vec<&str> = scenes
                .iter()
                .filter(|scene| adapter.mobile_cook || scene.cook == Cook::Desktop)
                .map(|scene| scene.name.as_str())
                .collect();
            for count in SHARD_COUNTS {
                let shards = shards(&scenes, count, adapter);
                assert!(
                    shards.iter().all(|shard| !shard.is_empty()),
                    "{adapter:?}, {count} shards: an empty one"
                );
                for shard in &shards {
                    let positions: Vec<usize> =
                        shard.iter().map(|name| names.iter().position(|n| n == name).unwrap()).collect();
                    assert!(positions.is_sorted(), "{adapter:?}, {count} shards: out of order");
                }
                let mut held: Vec<&str> = shards.concat();
                held.sort_unstable();
                let mut all = names.clone();
                all.sort_unstable();
                assert_eq!(held, all, "{adapter:?}, {count} shards: every scene it draws exactly once");
            }
        }
    }

    #[test]
    fn the_last_shard_takes_every_mobile_cook_scene_and_the_rest_are_dealt_without_them() {
        // A shard that draws one cooks the mobile content first, minutes on CI's runners, so one shard pays it.
        let scenes = committed_scenes();
        let (mobile, desktop): (Vec<Scene>, Vec<Scene>) =
            scenes.iter().cloned().partition(|scene| scene.cook == Cook::Mobile);
        assert!(!mobile.is_empty(), "the document has scenes that draw the mobile cook");
        for adapter in ADAPTERS {
            for count in SHARD_COUNTS {
                let mut with = shards(&scenes, count, adapter);
                let last = with.last_mut().expect("a shard");
                let held = last.iter().filter(|name| mobile.iter().any(|scene| scene.name == **name)).count();
                assert_eq!(held, if adapter.mobile_cook { mobile.len() } else { 0 }, "{adapter:?}, {count}");
                last.retain(|name| desktop.iter().any(|scene| scene.name == *name));
                assert_eq!(
                    with,
                    shards(&desktop, count, adapter),
                    "{adapter:?}, {count} shards: the same deal"
                );
            }
        }
    }

    #[test]
    fn a_run_that_can_t_draw_the_mobile_cook_names_the_scenes_it_leaves_out() {
        let scenes = committed_scenes();
        let mobile: Vec<&Scene> = scenes.iter().filter(|scene| scene.cook == Cook::Mobile).collect();
        for adapter in [LAVAPIPE, WARP] {
            let all = select(&scenes, Selection::All, adapter).unwrap();
            assert_eq!(all.left_out, mobile, "{adapter:?}");
            assert_eq!(all.drawn.len() + all.left_out.len(), scenes.len(), "{adapter:?}");
            // In shards, the one that would have drawn them says so, and no other.
            for index in 1..=3 {
                let shard = select(&scenes, Selection::Shard(Shard { index, count: 3 }), adapter).unwrap();
                assert_eq!(shard.left_out, if index == 3 { mobile.clone() } else { Vec::new() });
            }
            // Asked for by name, it's a failure: a run of nothing would read as a pass.
            let refused = select(&scenes, Selection::Scene(&mobile[0].name), adapter).unwrap_err();
            assert!(refused.contains(&mobile[0].name) && refused.contains("only a Metal run"), "{refused}");
        }
        assert!(select(&scenes, Selection::All, METAL).unwrap().left_out.is_empty());
        // The backend the run forces decides, and the host where it forces none.
        assert_eq!(Adapter::new(Some("metal"), "macos"), METAL);
        assert_eq!(Adapter::new(Some("vulkan"), "linux"), LAVAPIPE);
        assert_eq!(Adapter::new(Some("DX12"), "windows"), WARP);
        assert_eq!(Adapter::new(None, "macos"), METAL);
        assert_eq!(Adapter::new(Some(" "), "macos"), METAL, "a blank override forces none");
        assert!(
            !Adapter::new(None, "linux").mobile_cook && !Adapter::new(Some("vulkan"), "macos").mobile_cook
        );
    }

    #[test]
    fn a_selection_asks_for_the_mobile_cook_only_if_it_draws_it() {
        let scenes = committed_scenes();
        let needs = |selection, adapter| needs_on(&goldens(), selection, adapter).unwrap().mobile_content;
        for scene in &scenes {
            let mobile = scene.cook == Cook::Mobile;
            assert_eq!(needs(Selection::Scene(&scene.name), METAL), mobile, "{}", scene.name);
        }
        assert!(needs(Selection::All, METAL));
        assert!(!needs(Selection::All, LAVAPIPE) && !needs(Selection::All, WARP));
        // CI's two Metal shards: the first cooks nothing more.
        assert!(!needs(Selection::Shard(Shard { index: 1, count: 2 }), METAL));
        assert!(needs(Selection::Shard(Shard { index: 2, count: 2 }), METAL));
        // A run that selects one and wasn't given the cook stops before any scene.
        let mobile = scenes.iter().find(|scene| scene.cook == Cook::Mobile).expect("one");
        let content = |mobile| Paths {
            sandbox: PathBuf::new(),
            dev_sandbox: None,
            content: PathBuf::from("desktop"),
            mobile,
            goldens: PathBuf::new(),
            out: PathBuf::new(),
        };
        let given = content(Some(MobileContent { dir: PathBuf::from("mobile"), cook: None }));
        assert_eq!(content_for(&given, mobile), Path::new("mobile"));
        assert_eq!(content_for(&given, &scene("desktop", &[])), Path::new("desktop"));
        if Adapter::of_this_run().mobile_cook {
            let paths = Paths { goldens: goldens(), ..content(None) };
            let refused = run(&paths, Mode::Compare, Selection::Scene(&mobile.name), DEFAULT_SCENE_TIMEOUT)
                .unwrap_err();
            assert!(refused.contains("--mobile-content"), "{refused}");
        }
    }

    #[test]
    fn a_mobile_cook_scene_is_another_scene_s_frame_on_the_other_cook() {
        // Its twin draws the desktop cook with the same command line, so the two images side by side show what the
        // mobile cook does and nothing else. Whoever changes one's arguments changes the other's.
        let scenes = committed_scenes();
        for scene in &scenes {
            let mobile = scene.cook == Cook::Mobile;
            assert_eq!(scene.name.starts_with("cook-"), mobile, "{}: `cook-` names these scenes", scene.name);
            if mobile {
                let twin = scenes
                    .iter()
                    .find(|other| other.cook == Cook::Desktop && other.args == scene.args)
                    .unwrap_or_else(|| panic!("{} has no twin on the desktop cook", scene.name));
                assert_eq!(twin.dev, scene.dev, "{} and {} play in one sandbox", scene.name, twin.name);
                assert_eq!(twin.thresholds, scene.thresholds, "{} and {} share gates", scene.name, twin.name);
            }
        }
    }

    #[test]
    fn re_taking_a_twin_alone_names_its_mobile_cook_scene() {
        let scenes = committed_scenes();
        let after = |selection| left_to_retake(&scenes, &select(&scenes, selection, METAL).unwrap());
        assert_eq!(
            after(Selection::Scene("cover-snow-shelter-mobile-low")),
            ["cook-snow-shelter-mobile-low"]
        );
        assert!(after(Selection::Scene("cook-snow-shelter-mobile-low")).is_empty(), "it was just re-taken");
        assert!(after(Selection::Scene("turntable")).is_empty(), "it has no scene on the mobile cook");
        assert!(after(Selection::All).is_empty(), "a Metal run re-takes both");
    }

    #[test]
    fn a_folder_that_isn_t_the_mobile_cook_is_refused() {
        let dir = std::env::temp_dir().join(format!("sapphire_testkit_mobile_cook_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(check_mobile_cook(&dir).is_err(), "it has no manifest");
        let manifest = |magic: &[u8; 4], version: u32, keys: u8, cook: &str| {
            let mut bytes = vec![0; 36 + 32 * usize::from(keys)];
            bytes[..4].copy_from_slice(magic);
            bytes[4..8].copy_from_slice(&version.to_le_bytes());
            bytes[28] = keys;
            bytes[29] = cook.len() as u8;
            bytes.extend(cook.bytes());
            bytes.extend(b"\x05audio");
            fs::write(dir.join("release.smanifest"), bytes).unwrap();
        };
        for (version, keys) in [(1, 0), (2, 2)] {
            manifest(b"SMAN", version, keys, "mobile");
            assert_eq!(check_mobile_cook(&dir), Ok(()));
            manifest(b"SMAN", version, keys, "desktop");
            assert!(check_mobile_cook(&dir).unwrap_err().contains("isn't the mobile cook"));
        }
        for (magic, version, keys) in [(b"NOPE", 2, 0), (b"SMAN", 3, 0), (b"SMAN", 2, 5)] {
            manifest(magic, version, keys, "mobile");
            assert!(check_mobile_cook(&dir).is_err());
        }
        fs::write(dir.join("release.smanifest"), b"SMAN").unwrap();
        assert!(check_mobile_cook(&dir).is_err(), "it's cut short");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_run_s_last_line_gives_the_mobile_cook_s_price() {
        let timing =
            |cook, status| Timing { scene: String::new(), cook, family: None, seconds: 30.0, status };
        let desktop = timing(Cook::Desktop, Status::Ok);
        let cook = Some(Duration::from_secs(300));
        assert_eq!(mobile_cook_cost(&[desktop], cook), None);
        assert_eq!(mobile_cook_cost(&[timing(Cook::Mobile, Status::LeftOut)], None), None);
        let drawn = [
            timing(Cook::Desktop, Status::Ok),
            timing(Cook::Mobile, Status::Ok),
            timing(Cook::Mobile, Status::Failed),
        ];
        assert_eq!(
            mobile_cook_cost(&drawn, cook).as_deref(),
            Some("the mobile cook: 2 scene(s) in 1.0 min after cooking it in 5.0, 6.0 min of this run")
        );
        assert_eq!(mobile_cook_cost(&drawn, None).as_deref(), Some("the mobile cook: 2 scene(s) in 1.0 min"));
    }

    #[test]
    fn without_costs_shards_deal_the_scenes_out_in_turn() {
        // As the runner split them before it had costs.
        for count in SHARD_COUNTS {
            let slices = split(&[1; 95], count);
            assert!(slices.iter().enumerate().all(|(position, &slice)| slice == position % count), "{count}");
        }
        let scenes = committed_scenes();
        assert_eq!(costs(&scenes.iter().collect::<Vec<_>>(), None), vec![1; scenes.len()]);
        assert_eq!(Family::from_backend("metal"), None);
        assert_eq!(Family::from_backend("Vulkan"), Some(Family::Lavapipe));
        assert_eq!(Family::from_backend("dx12"), Some(Family::Warp));
    }

    #[test]
    fn a_scene_without_a_cost_still_lands_in_one_shard() {
        let mut scenes = committed_scenes();
        scenes.insert(3, scene("scene-added-since", &[]));
        scenes.retain(|scene| scene.cook == Cook::Desktop);
        for adapter in [LAVAPIPE, WARP] {
            let costs = costs(&scenes.iter().collect::<Vec<_>>(), adapter.family);
            assert_eq!(costs[3], *costs.iter().max().unwrap(), "{adapter:?}: counts as the costliest");
            for count in SHARD_COUNTS {
                let shards = shards(&scenes, count, adapter);
                let holding = shards.iter().filter(|shard| shard.contains(&"scene-added-since")).count();
                assert_eq!(holding, 1, "{adapter:?}, {count} shards");
                assert_eq!(shards.iter().map(Vec::len).sum::<usize>(), scenes.len());
            }
        }
    }

    #[test]
    fn splitting_by_cost_shortens_ci_s_slowest_shard() {
        let scenes: Vec<Scene> =
            committed_scenes().into_iter().filter(|scene| scene.cook == Cook::Desktop).collect();
        let ci = include_str!("../../../.github/workflows/ci.yml");
        for (job, family, alias, count) in
            [("golden-linux", Family::Lavapipe, "vk", 14), ("golden-windows", Family::Warp, "D3D12", 22)]
        {
            let heading = format!("  {job}:");
            let lines: Vec<_> = ci
                .lines()
                .skip_while(|line| *line != heading)
                .skip(1)
                .take_while(|line| line.starts_with("    ") || line.is_empty())
                .map(str::trim)
                .collect();
            let matrix = (1..=count).collect::<Vec<_>>();
            assert!(lines.contains(&format!("shard: {matrix:?}").as_str()), "{family:?} matrix");
            assert!(lines.contains(&format!("shards: '{count}'").as_str()), "{family:?} shard count");
            assert_eq!(
                shards(&scenes, count, Adapter::new(Some(alias), "")),
                shards(&scenes, count, Adapter { family: Some(family), mobile_cook: false }),
                "{alias} must use {family:?}'s costs",
            );
            let costs = costs(&scenes.iter().collect::<Vec<_>>(), Some(family));
            let slowest = |slices: &[usize]| {
                let mut loads = vec![0_u64; count];
                slices.iter().zip(&costs).for_each(|(&slice, &cost)| loads[slice] += u64::from(cost));
                loads.into_iter().max().unwrap()
            };
            let in_turn: Vec<usize> = (0..scenes.len()).map(|position| position % count).collect();
            let by_cost = slowest(&split(&costs, count));
            assert!(by_cost < slowest(&in_turn), "{family:?}");
            // Longest-first is within 4/3 of the best split, and an equal share bounds that below.
            let share = costs.iter().copied().map(u64::from).sum::<u64>().div_ceil(count as u64);
            assert!(by_cost * 3 <= share * 4, "{family:?}: {by_cost} against a share of {share}");
        }
    }

    /// The scenes whose subject is the water itself, drawn as the tier ships it, caustics and all (M6 H8a): they
    /// name no `--caustics`.
    const WATER_AS_IT_SHIPS: [&str; 35] = [
        "water-lake-day",
        "water-lake-mobile-high",
        "water-lake-character-mobile-high",
        "water-refraction",
        "water-underwater",
        "water-wading",
        "water-waves-calm",
        "water-waves-storm",
        "water-river-dusk",
        "water-floaters",
        "swim-pool-surface",
        "water-wake",
        "ocean-coast-desktop-high",
        "ocean-coast-desktop-low",
        "ocean-coast-mobile-high",
        "ocean-coast-storm",
        "ocean-storm-rain",
        "coast-shore-waves-a",
        "coast-shore-waves-b",
        "water-falls-desktop-high",
        "water-falls-desktop-low",
        "water-falls-mobile-high",
        "water-falls-far",
        "water-falls-far-mobile-high",
        "nature-golden-hour",
        "water-lake-mobile-low",
        "water-wading-mobile-low",
        "water-wake-mobile-low",
        "water-waves-calm-mobile-low",
        "water-waves-storm-mobile-low",
        "water-falls-mobile-low",
        "ocean-coast-mobile-low",
        "coast-shore-waves-mobile-low",
        "ocean-storm-rain-mobile-low",
        "water-underwater-mobile-low",
    ];

    #[test]
    fn only_the_ambient_scenes_take_ambient_occlusion_and_a_grid() {
        // Every scene from before M1 W5 pins AO off and loads no grid, so it draws as it did; the
        // ambient scenes pin fog off instead. A zone's brings its grid and pins nothing, since it's its look, but
        // the benchmark district's: it gained a grid and reflection probes in M6 B4, and its scenes pin both off,
        // as M5 drew it; and the benchmark nature zone's, which pin off the fog volumes M6 V2 gave it.
        // A `cook-` scene (M6 C18) is another's frame on the mobile cook, its arguments that one's.
        let (mut district, mut nature, mut as_it_ships) = (0, 0, 0);
        for scene in committed_scenes().into_iter().filter(|scene| scene.cook == Cook::Desktop) {
            let pinned = |flag: &str, value: &str| scene.args.windows(2).any(|pair| pair == [flag, value]);
            if scene.value("--zone").is_some_and(|zone| zone == "district" || zone.starts_with("district:")) {
                assert!(
                    scene.has("--no-probe-grid") && scene.has("--no-reflection-probes"),
                    "{}",
                    scene.name
                );
                district += 1;
            }
            // The nature zone gained fog volumes in M6 V2: every scene of it but their own and the cave's darkness
            // (M6 V3) pins them off, as it drew before them.
            if scene.value("--zone").is_some_and(|zone| zone == "nature" || zone.starts_with("nature:"))
                && !scene.name.starts_with("fog-volume-")
                && !scene.name.starts_with("darkness-")
            {
                assert!(
                    scene.has("--no-fog-volumes"),
                    "{} pins the nature zone's fog volumes off",
                    scene.name
                );
                nature += 1;
            }
            // The nature zone's trees shed in M6 G5: every scene of it but the falling leaves' own pins shedding off,
            // as it drew before them.
            if scene.value("--zone").is_some_and(|zone| zone == "nature" || zone.starts_with("nature:"))
                && !scene.name.starts_with("forest-leaves-")
            {
                assert!(pinned("--shedding", "off"), "{} pins the nature zone's shedding off", scene.name);
            }
            // Water shows the sun's caustics since M6 H4, and the picture wobbles under it: every scene of a zone with
            // water, and of the course with its pool's water drawn, says whether it shows them: off for those whose
            // subject is something else, on for the caustics' own; but the scenes of the water itself
            // (`WATER_AS_IT_SHIPS`, M6 H8a), which take what the tier ships.
            let zone = scene.value("--zone").and_then(|zone| zone.split(':').next());
            if zone.is_some_and(|zone| zone == "nature" || zone == "water_garden") || scene.has("--zone-open")
            {
                let ships = WATER_AS_IT_SHIPS.contains(&scene.name.as_str());
                assert!(
                    ships != scene.has("--caustics"),
                    "{} says whether the water shows its caustics, --caustics on or off, unless it's one of the water \
                     scenes drawn as the tier ships it",
                    scene.name
                );
                as_it_ships += usize::from(ships);
            }
            if scene.name.starts_with("ambient-") {
                assert!(pinned("--fog", "off"), "{}", scene.name);
            } else if scene.name.starts_with("zone-trip-") {
                // A trip's zones bring their grids, a replay's trips taking them there (M5 M6).
                assert!(scene.has("--capture-through-trips") && pinned("--ao", "off"), "{}", scene.name);
                assert!(!scene.has("--probes"), "{}", scene.name);
            } else if scene.name.starts_with("zone-") {
                assert!(scene.has("--zone"), "{}", scene.name);
            } else if scene.name.starts_with("game-ward-") || scene.name.starts_with("game-photo-") {
                // The game as it ships, on the zone's own look, at a tier no device chooses for it; photo mode
                // (M6 W18) over it too.
                assert!(scene.has("--game"), "{}", scene.name);
                assert!(pinned("--tier", "desktop-high"), "{}", scene.name);
            } else if scene.name.starts_with("lod-crowd-") {
                // A crowd at mixed levels (M5 D5) stands in the hub, as the hub's people scenes do.
                assert!(
                    scene.has("--zone") && scene.has("--tier") && pinned("--ao", "off"),
                    "{}",
                    scene.name
                );
            } else if scene.name.starts_with("crowd-hub-grounded") {
                // A crowd its capsules ground (M5 L18) stands in the hub on a tier as it ships: the
                // tier's ambient occlusion is the picture.
                assert!(scene.has("--zone") && scene.has("--tier") && !scene.has("--ao"), "{}", scene.name);
            } else if scene.name.starts_with("tier-") || scene.name.starts_with("lod-") {
                // A tier as it ships (M4 T0), whose GTAO, on the desktops, the thermal ladder's rungs
                // shed (Mobile-High's capsules alone since M6 F3); its levels of detail (M5 D4) too.
                assert!(scene.has("--tier") && !scene.has("--ao"), "{}", scene.name);
            } else if scene.name.starts_with("fog-volume-") || scene.name.starts_with("darkness-") {
                // A zone's fog volumes (M6 V2) and their darkness (M6 V3) walked on a tier as it ships: each tier's
                // count, falloff and lifts, and its ambient occlusion, are the picture.
                assert!(scene.has("--zone") && scene.has("--tier") && !scene.has("--ao"), "{}", scene.name);
                assert!(!scene.has("--probes"), "{}", scene.name);
            } else if scene.name.starts_with("upscale-") {
                // A phone tier's upscaler (M5 L14), on the tier as it ships, or with AO off under a screen effect.
                assert!(scene.has("--tier") && !scene.has("--probes"), "{}", scene.name);
            } else if scene.name.starts_with("cloud-shafts-") {
                // Light shafts through the storm deck's gaps (M6 V16): AO pinned off on the desktops, whose temporal
                // AA writes the depth the shafts find the sky in, and left to Mobile-High, whose scene prepass runs
                // on the frames that draw its shafts and writes it there (M6 F3), its AO capsules alone.
                let mobile_high = pinned("--tier", "mobile-high");
                assert!(scene.has("--tier") && !scene.has("--probes"), "{}", scene.name);
                assert!(pinned("--ao", "off") || (mobile_high && !scene.has("--ao")), "{}", scene.name);
            } else if scene.name.starts_with("cutin-") {
                // A cut-in (M5 L10) on a tier as it ships, AO pinned off where the tier has it, or left to a phone
                // tier, as the upscaler's are.
                let phone = scene.value("--tier").is_some_and(|tier| tier.starts_with("mobile-"));
                assert!(scene.has("--tier") && !scene.has("--probes"), "{}", scene.name);
                assert!(pinned("--ao", "off") || (phone && !scene.has("--ao")), "{}", scene.name);
            } else {
                assert!(pinned("--ao", "off"), "{}", scene.name);
                assert!(!scene.has("--probes"), "{}", scene.name);
            }
        }
        assert!(district >= 11, "the district's scenes are found by their `--zone`: {district}");
        assert!(nature >= 4, "the nature zone's scenes are found by their `--zone`: {nature}");
        assert_eq!(
            as_it_ships,
            WATER_AS_IT_SHIPS.len(),
            "each water scene drawn as the tier ships it is there"
        );
    }

    #[test]
    fn only_the_hud_scenes_draw_the_interface_and_they_cover_spec_5_17_s_aspect_ratios() {
        let mut sizes = Vec::new();
        // But the `cook-` scenes (M6 C18), each its twin's frame at its twin's size.
        for scene in committed_scenes().into_iter().filter(|scene| scene.cook == Cook::Desktop) {
            let hud = scene.has("--hud");
            // `arena-fight-hit`, `arena-skirmish`, `arena-boss`, `arena-captain` and the ward's fights show the
            // bars reading a real fight. A cut-in (M5 L10) plays under the HUD, so every `cutin-` scene draws it.
            let name = scene.name.as_str();
            let expected = name.starts_with("hud-")
                || name.starts_with("game-hud-")
                || name.starts_with("cutin-")
                || ["arena-fight-hit", "arena-skirmish", "arena-boss", "arena-captain"].contains(&name)
                || ["fight-ward-market", "fight-ward-terrace"].contains(&name);
            assert_eq!(hud, expected, "{name}");
            let display_text = scene.has("--display-text");
            assert_eq!(display_text, name.starts_with("display-text-"), "{name}");
            if name.starts_with("game-") {
                continue;
            }
            let size = scene.value("--size").expect("the runner's size").to_owned();
            if hud {
                sizes.push(size);
            } else if !display_text
                && !name.starts_with("tier-")
                && !name.starts_with("lod-")
                && !name.starts_with("upscale-")
                && !name.starts_with("zone-district-")
                && name != "lookdev-night-stars"
                && name != "water-rain-rings"
                && !name.starts_with("water-wading")
            {
                // The tier scenes (M4 T0), the levels' (M5 D4) and the upscaler's (M5 L14) draw a phone's frame at a
                // phone's shape, and the benchmark district's (M5 X4) draw small, since lavapipe and WARP draw them on
                // every pull request. `lookdev-night-stars` (M5 L17) draws at 1280 × 720, where the nebula's own
                // grid of stars is big enough to draw, and `water-rain-rings` (M6 H6) at 1920 × 1080, where the
                // water's pixels by the player are a few millimetres across, under the rain's rings' fade; the
                // wading scenes (M6 H6b) at 1280 × 720, a phone's frame, for the legs' rings on the shelf (the
                // zone walk's camera is its own, so a closer `--zoom` only crops the legs).
                assert_eq!(size, SIZE, "{name}");
            }
        }
        for (ratio, size) in [("4:3", "480x360"), ("16:9", "640x360"), ("21:9", "840x360")] {
            assert!(sizes.iter().any(|given| given == size), "no HUD scene at {ratio}");
        }
    }

    /// Spec §5.17's aspect ratios again, for the game's screens: Japanese in all three, as exit test 4 wants.
    #[test]
    fn the_screens_scenes_cover_the_aspect_ratios_in_japanese() {
        let scenes = committed_scenes();
        let size_of = |name: &str| {
            let scene = scenes.iter().find(|scene| scene.name == name).expect("the scene");
            assert_eq!(scene.value("--ui-locale"), Some("ja"), "{name}");
            let (width, height) =
                scene.value("--size").and_then(|size| size.split_once('x')).expect("a size");
            width.parse::<f32>().expect("a width") / height.parse::<f32>().expect("a height")
        };
        assert!((size_of("game-title-tablet-ja") - 4.0 / 3.0).abs() < 0.01);
        assert!((size_of("game-title-wide-ja") - 16.0 / 9.0).abs() < 0.01);
        assert!((size_of("game-title-ultrawide-ja") - 21.0 / 9.0).abs() < 0.01);
        // And the Steam Deck's 16:10 (M4 S4), every screen in each language.
        assert!((size_of("game-title-deck-ja") - 16.0 / 10.0).abs() < 0.01);
        // Every screen at 16:9 has its Deck scene. The ward's gate is a fight's, A2's option variants (larger
        // text, subtitle bands), A3's notice at the larger text and M6 W26's pause over the held fight show
        // screens the Deck already has, and the boot's update is the boot screen's layout, which the boot's
        // scenes hold at the widest and narrowest aspects, the Deck's between them.
        let names: Vec<&str> = scenes.iter().map(|scene| scene.name.as_str()).collect();
        let missing: Vec<&str> = names
            .iter()
            .copied()
            .filter(|name| name.starts_with("game-") && name.contains("-wide-"))
            .filter(|name| {
                ![
                    "game-ward-gate-",
                    "game-display-larger-text-",
                    "game-subtitle-band-",
                    "game-notice-larger-text-",
                    "game-boot-update-",
                    "game-pause-held-",
                ]
                .iter()
                .any(|variant| name.starts_with(variant))
            })
            .filter(|name| !names.contains(&name.replace("-wide-", "-deck-").as_str()))
            .collect();
        assert!(missing.is_empty(), "screens at 16:9 without a Deck scene: {missing:?}");
    }

    #[test]
    fn a_path_under_tests_is_found_from_the_goldens_and_exists() {
        let paths = Paths {
            sandbox: PathBuf::new(),
            dev_sandbox: None,
            content: PathBuf::new(),
            mobile: None,
            goldens: goldens(),
            out: PathBuf::new(),
        };
        assert_eq!(scene_arg("--replay", &paths), OsString::from("--replay"));
        let mut replays = 0;
        for scene in committed_scenes() {
            for arg in scene.args.iter().filter(|arg| arg.starts_with("tests/")) {
                assert!(Path::new(&scene_arg(arg, &paths)).is_file(), "{}: {arg}", scene.name);
                replays += 1;
            }
        }
        assert!(replays > 0, "a scene plays a committed replay");
    }

    #[test]
    fn only_the_debug_draw_scene_turns_debug_draw_on() {
        for scene in committed_scenes() {
            assert_eq!(scene.has("--debug-draw"), scene.name.starts_with("debugdraw-"), "{}", scene.name);
        }
    }

    #[test]
    fn only_the_debug_scenes_show_a_debug_view_and_each_its_own() {
        for scene in committed_scenes() {
            let view = scene.value("--debug-view");
            match scene.name.strip_prefix("debug-") {
                Some(name) => assert!(view.is_some_and(|view| name.starts_with(view)), "{}", scene.name),
                None => assert_eq!(view, None, "{}", scene.name),
            }
        }
    }

    #[test]
    fn only_the_taa_render_scale_pair_has_gates_of_its_own() {
        // The document says why theirs is a tighter mean (review DV-2); the same gates hold each against the
        // other in `a_capture_that_lost_its_scene_s_feature_fails_the_golden`.
        let default = Thresholds::default();
        for scene in committed_scenes() {
            match scene.name.as_str() {
                "turntable-taa" | "turntable-taa-upsampled" => {
                    assert!(scene.thresholds.mean < default.mean, "{}", scene.name);
                    assert_eq!(scene.thresholds, Thresholds { mean: scene.thresholds.mean, ..default });
                }
                _ => assert_eq!(scene.thresholds, default, "{}", scene.name),
            }
        }
    }

    /// A committed golden, from `tests/golden`.
    fn committed(scene: &str, family: &str) -> Image {
        let name = format!("{scene}.{family}.png");
        Image::read_png(&goldens().join(name)).unwrap()
    }

    #[test]
    fn a_capture_that_lost_its_scene_s_feature_fails_the_golden() {
        // Review DV-2. Each pair's arguments differ in one thing a scene exists to show: the bangs'
        // soft shadow, MSAA, the render scale; so each golden read as the other is that feature
        // gone wrong. The tier pairs aren't here: `eyes-front` and `eyes-mobile`, and `hair-shadow`
        // and `hair-shadow-mobile`, stay within the gates (mean 0.0096, p99 0.054, worst tile 0.057
        // at most), moving a little everywhere and no more locally than lavapipe's noise.
        let scenes = committed_scenes();
        let thresholds = |name: &str| scenes.iter().find(|scene| scene.name == name).unwrap().thresholds;
        for family in GOLDEN_FAMILIES {
            for (first, second) in [
                ("hair-shadow-soft", "hair-shadow"),
                ("turntable", "turntable-msaa-off"),
                ("turntable", "turntable-render-scale"),
                ("turntable-taa", "turntable-taa-upsampled"),
            ] {
                let first_image = committed(first, family);
                let second_image = committed(second, family);
                for (golden, actual, golden_image, actual_image) in [
                    (first, second, &first_image, &second_image),
                    (second, first, &second_image, &first_image),
                ] {
                    let thresholds = thresholds(golden);
                    let comparison = golden::compare(golden_image, actual_image, &thresholds).unwrap();
                    assert!(
                        !comparison.passes(&thresholds),
                        "{actual} passes as {golden} on {family}: mean {}, p{} {}, worst tile {}",
                        comparison.mean,
                        comparison.percentile,
                        comparison.percentile_value,
                        comparison.worst_tile,
                    );
                }
            }
        }
    }

    #[test]
    fn a_small_wrong_patch_fails_the_golden() {
        // Review DV-2: before the tile gate a centered 40 px patch passed these scenes; on
        // `lookdev-face` an eye is about 30 px wide, so a whole eye could go wrong.
        const SIDE: usize = 6;
        let scenes = committed_scenes();
        for family in GOLDEN_FAMILIES {
            for name in ["eyes-front", "lookdev-face", "hair-shadow", "turntable", "lookdev-town-hero"] {
                let golden = committed(name, family);
                let mut actual = golden.clone();
                let (width, height) = (actual.width as usize, actual.height as usize);
                for y in (height - SIDE) / 2..(height + SIDE) / 2 {
                    for x in (width - SIDE) / 2..(width + SIDE) / 2 {
                        let start = (y * width + x) * 4;
                        actual.rgba[start..start + 3].fill(128);
                    }
                }
                let thresholds = scenes.iter().find(|scene| scene.name == name).unwrap().thresholds;
                let comparison = golden::compare(&golden, &actual, &thresholds).unwrap();
                assert!(
                    !comparison.passes(&thresholds),
                    "a {SIDE} px patch passes {name} on {family}: mean {}, p{} {}, worst tile {}",
                    comparison.mean,
                    comparison.percentile,
                    comparison.percentile_value,
                    comparison.worst_tile,
                );
            }
        }
    }

    #[test]
    fn reads_the_backend_family_from_the_adapter_record() {
        let dir = std::env::temp_dir().join(format!("sapphire_testkit_scenes_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let capture = dir.join("scene.png");
        fs::write(dir.join("scene.adapter.txt"), "backend=vulkan\nadapter=llvmpipe (LLVM 19)\n").unwrap();
        assert_eq!(backend_family(&capture).unwrap(), "vulkan-lavapipe");
        fs::write(dir.join("scene.adapter.txt"), "backend=metal\n").unwrap();
        assert!(backend_family(&capture).is_err(), "no adapter line");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_unknown_scenes_and_empty_shards() {
        let paths = Paths {
            sandbox: PathBuf::from("unused"),
            dev_sandbox: None,
            content: PathBuf::from("unused"),
            mobile: None,
            goldens: goldens(),
            out: PathBuf::from("unused"),
        };
        let run = |selection| run(&paths, Mode::Compare, selection, DEFAULT_SCENE_TIMEOUT).unwrap_err();
        assert!(run(Selection::Scene("no-such-scene")).contains("turntable"));
        assert!(run(Selection::Shard(Shard { index: 999, count: 999 })).contains("holds none"));
        // A run with no document stops before any scene, naming it.
        let paths = Paths { goldens: PathBuf::from("unused"), ..paths };
        let missing = super::run(&paths, Mode::Compare, Selection::All, DEFAULT_SCENE_TIMEOUT).unwrap_err();
        assert!(missing.contains(document::FILE_NAME), "{missing}");
    }

    #[test]
    fn a_shipping_scene_plays_in_the_shipping_sandbox_and_a_dev_scene_in_the_dev_one() {
        let paths = Paths {
            sandbox: PathBuf::from("shipping"),
            dev_sandbox: Some(PathBuf::from("dev")),
            content: PathBuf::new(),
            mobile: None,
            goldens: PathBuf::new(),
            out: PathBuf::new(),
        };
        let shipping = scene("shipping", &[]);
        let dev = Scene { dev: true, ..scene("dev", &[]) };
        assert_eq!(sandbox_for(&paths, &shipping), Path::new("shipping"));
        assert_eq!(sandbox_for(&paths, &dev), Path::new("dev"));
        let without = Paths { dev_sandbox: None, ..paths };
        assert_eq!(sandbox_for(&without, &shipping), Path::new("shipping"));
    }

    #[test]
    fn a_scene_that_asks_for_the_development_sandbox_plays_in_it() {
        // Every committed scene that says `dev: true` needs the development sandbox, which a run without it
        // refuses before any scene; the others play in the shipping one, so a run of them needs none.
        let paths = Paths {
            sandbox: PathBuf::from("unused"),
            dev_sandbox: None,
            content: PathBuf::from("unused"),
            mobile: None,
            goldens: goldens(),
            out: PathBuf::from("unused"),
        };
        let scenes = committed_scenes();
        let needs = |selection| needs_on(&paths.goldens, selection, METAL).unwrap().dev_sandbox;
        let shipping = scenes.iter().find(|scene| !scene.dev).expect("a shipping scene");
        assert!(!needs(Selection::Scene(&shipping.name)));
        let dev: Vec<&Scene> = scenes.iter().filter(|scene| scene.dev).collect();
        assert_eq!(needs(Selection::All), !dev.is_empty());
        let adapter = Adapter::of_this_run();
        for scene in dev {
            assert!(needs(Selection::Scene(&scene.name)), "{}", scene.name);
            let refused =
                run(&paths, Mode::Compare, Selection::Scene(&scene.name), DEFAULT_SCENE_TIMEOUT).unwrap_err();
            // A backend that can't sample the mobile cook refuses such a scene for that first, as it selects it,
            // before asking for a sandbox (`cook-deform-trench-mobile-high` on lavapipe and WARP).
            let why = if scene.cook == Cook::Mobile && !adapter.mobile_cook {
                CANT_DRAW_MOBILE
            } else {
                "--dev-sandbox"
            };
            assert!(refused.contains(why), "{refused}");
        }
    }

    /// The side of a fake sandbox's capture.
    const FAKE_SIDE: u32 = 8;

    pub(super) fn fake_image(side: u32) -> Image {
        Image { width: side, height: side, rgba: [40, 80, 120, 255].repeat((side * side) as usize) }
    }

    /// In a fake sandbox's environment: what it does (see [`fake_sandbox`]).
    const FAKE_ENV: &str = "SAPPHIRE_TESTKIT_FAKE_SANDBOX";
    /// In a fake crash monitor's environment: the file it writes as it exits.
    const MONITOR_MARKER_ENV: &str = "SAPPHIRE_TESTKIT_FAKE_MONITOR_MARKER";

    /// This test binary started again as a fake sandbox doing `behaviour`, with only
    /// [`fake_sandbox`] selected. The runner adds the capture's arguments after the `--`, where the
    /// test harness takes them as test names to match exactly, which they never do.
    pub(super) fn fake(behaviour: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().expect("the test binary"));
        command
            .args(["--exact", "scenes::tests::fake_sandbox", "--nocapture", "--"])
            .env(FAKE_ENV, behaviour);
        command
    }

    /// Not a test of its own: the stand-in for the sandbox and its crash monitor that
    /// [`a_scene_past_its_deadline_is_stopped_and_the_run_goes_on`] starts (see [`fake`]). Without
    /// [`FAKE_ENV`] it does nothing.
    #[test]
    fn fake_sandbox() {
        let Ok(behaviour) = std::env::var(FAKE_ENV) else { return };
        if behaviour == "monitor" {
            // As `sapphire_crash`'s monitor does, it exits once the sandbox's end of its stdin closes.
            let _ = io::stdin().read_to_end(&mut Vec::new());
            fs::write(std::env::var(MONITOR_MARKER_ENV).expect("the marker's path"), "exited")
                .expect("the marker");
            return;
        }
        let args: Vec<String> = std::env::args().collect();
        let capture = args.windows(2).find(|pair| pair[0] == "--capture").map(|pair| PathBuf::from(&pair[1]));
        let capture = capture.expect("--capture <png>");
        // Like the real monitor, it inherits this process's output and holds a lifeline only this
        // process has, until this process is gone.
        let mut monitor = fake("monitor")
            .env(MONITOR_MARKER_ENV, capture.with_extension("monitor-exited"))
            .stdin(Stdio::piped())
            .spawn()
            .expect("the fake monitor");
        let lifeline = monitor.stdin.take();
        // More than a pipe holds (64 KiB on Linux) on each of stdout and stderr.
        let chatter = |lines: usize| {
            for line in 0..lines {
                writeln!(io::stdout(), "stdout line {line}: {}", "x".repeat(100)).expect("stdout");
                eprintln!("stderr line {line}: {}", "x".repeat(100));
            }
        };
        match behaviour.as_str() {
            "hang" => {}
            "stall" => {
                chatter(1000);
                eprintln!("stalling now");
            }
            "fail-one" | "fail-two" => {
                eprintln!("failing now");
                drop(lifeline);
                monitor.wait().expect("the fake monitor's exit");
                std::process::exit(42);
            }
            "chatty" | "wrong-size-golden" | "corrupt-golden" | "truncated" | "missing-count"
            | "missing-capture" | "one-code" => {
                assert_eq!(std::env::var("SAPPHIRE_LOG").unwrap(), "info");
                if behaviour != "missing-count" {
                    eprintln!("captured frame first_use=0");
                }
                if behaviour == "chatty" {
                    chatter(2000);
                }
                let mut image = fake_image(FAKE_SIDE);
                if behaviour == "one-code" {
                    image.rgba[0] += 1;
                }
                if behaviour != "missing-capture" {
                    image.write_png(&capture).expect("the capture");
                }
                if behaviour == "truncated" {
                    let bytes = fs::read(&capture).expect("the capture");
                    fs::write(&capture, &bytes[..bytes.len() / 2]).expect("half the capture");
                }
                let record = "backend=vulkan\nadapter=llvmpipe (fake)\n";
                fs::write(capture.with_extension("adapter.txt"), record).expect("the adapter record");
                // A clean exit closes the lifeline, as the real sandbox's does, and waits.
                drop(lifeline);
                monitor.wait().expect("the fake monitor's exit");
                return;
            }
            other => panic!("no fake sandbox does {other:?}"),
        }
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    #[test]
    fn a_scene_past_its_deadline_is_stopped_and_the_run_goes_on() {
        // Both deadlines are real and unchanged. Independent output directories let these
        // process-lifecycle cases wait concurrently; each must continue to a successful capture.
        std::thread::scope(|scope| {
            let hang = scope.spawn(|| {
                let expected = [("fake-hang", "timed-out"), ("fake-chatty", "updated")];
                check_fake_run("deadline-hang", Mode::Update, &expected);
            });
            let stall = scope.spawn(|| {
                let expected = [("fake-stall", "timed-out"), ("fake-chatty", "updated")];
                check_fake_run("deadline-stall", Mode::Update, &expected);
            });
            hang.join().unwrap();
            stall.join().unwrap();
        });
    }

    #[test]
    fn consecutive_failures_are_collected_before_the_next_success() {
        // Failure accumulation still covers consecutive errors in one runner, without paying
        // two deadlines serially. Each child really exits unsuccessfully and reaps its monitor.
        check_fake_run(
            "failures",
            Mode::Update,
            &[("fake-fail-one", "error"), ("fake-fail-two", "error"), ("fake-chatty", "updated")],
        );
    }

    #[test]
    fn a_golden_or_capture_that_can_t_be_compared_fails_its_scene_and_the_run_goes_on() {
        // Review DV-8: each of these stopped the whole run, naming no scene.
        check_fake_run(
            "unreadable",
            Mode::Compare,
            &[
                ("fake-missing-capture", "error"),
                ("fake-wrong-size-golden", "error"),
                ("fake-corrupt-golden", "error"),
                ("fake-truncated", "error"),
                ("fake-chatty", "ok"),
            ],
        );
    }

    #[test]
    fn update_keeps_a_capture_cut_short_out_of_the_goldens() {
        // It would pass for a golden until the next run compared against it.
        check_fake_run(
            "update-truncated",
            Mode::Update,
            &[("fake-truncated", "error"), ("fake-chatty", "updated")],
        );
    }

    #[test]
    fn missing_counts_block_comparison_and_update() {
        for (mode, status) in [(Mode::Compare, "ok"), (Mode::Update, "updated")] {
            check_fake_run(
                &format!("counts-{status}"),
                mode,
                &[("fake-missing-count", "error"), ("fake-chatty", status)],
            );
        }
    }

    #[test]
    fn the_capture_must_match_the_row_even_on_update() {
        let root = std::env::temp_dir().join(format!("sapphire_testkit_size_{}", std::process::id()));
        let paths = Paths {
            sandbox: PathBuf::from("unused"),
            dev_sandbox: None,
            content: PathBuf::from("unused"),
            mobile: None,
            goldens: root.join("goldens"),
            out: root.join("out"),
        };
        fs::create_dir_all(&paths.goldens).unwrap();
        let golden = paths.goldens.join("size.vulkan-lavapipe.png");
        let row = |size: u32| {
            let text = format!(
                r#"(type:"sapphire::testkit::GoldenScenes",version:1,data:(scenes:[
                (name:"size", ticks:1, size:"{size}x{size}")]))"#
            );
            fs::write(paths.goldens.join(document::FILE_NAME), text).unwrap();
            scenes(&paths.goldens).unwrap()
        };
        let capture = |size, mode| {
            let scenes = row(size);
            let chosen = select(&scenes, Selection::All, LAVAPIPE).unwrap();
            run_scenes(&chosen, &paths, mode, DEFAULT_SCENE_TIMEOUT, &|_| fake("chatty")).unwrap()
        };
        let large = FAKE_SIDE * 2;
        assert!(capture(large, Mode::Update)[0].contains("scene requires"));
        assert!(!golden.exists());
        fake_image(large).write_png(&golden).unwrap();
        let original = fs::read(&golden).unwrap();
        assert!(capture(large, Mode::Update)[0].contains("scene requires"));
        assert_eq!(fs::read(&golden).unwrap(), original);
        assert!(paths.out.join("size.vulkan-lavapipe.actual.png").is_file());
        assert!(capture(FAKE_SIDE, Mode::Update).is_empty());
        assert!(capture(large, Mode::Compare)[0].contains("scene requires"));
        fs::remove_dir_all(root).unwrap();
    }

    fn check_fake_run(group: &str, mode: Mode, expected: &[(&'static str, &'static str)]) {
        let dir = std::env::temp_dir().join(format!("sapphire_testkit_{group}_{}", std::process::id()));
        let paths = Paths {
            sandbox: PathBuf::from("unused"),
            dev_sandbox: None,
            content: PathBuf::from("unused"),
            mobile: None,
            goldens: dir.join("goldens"),
            out: dir.join("out"),
        };
        let scenes: Vec<Scene> = expected.iter().map(|&(name, _)| scene(name, &["--plain-post"])).collect();
        // A fake is lavapipe's (its adapter record), which leaves out a scene that draws the mobile cook.
        let phone = Scene { cook: Cook::Mobile, ..scene("fake-phone", &["--tier", "mobile-low"]) };
        let selected = Selected { drawn: scenes.iter().collect(), left_out: vec![&phone] };
        let timeout = Duration::from_secs(3);
        let golden_of = |name: &str| paths.goldens.join(format!("{name}.vulkan-lavapipe.png"));
        if mode == Mode::Compare {
            fs::create_dir_all(&paths.goldens).unwrap();
            for &(name, _) in expected {
                match name {
                    "fake-missing-capture" => {}
                    "fake-wrong-size-golden" => {
                        fake_image(FAKE_SIDE * 2).write_png(&golden_of(name)).unwrap()
                    }
                    "fake-corrupt-golden" => fs::write(golden_of(name), "not a PNG").unwrap(),
                    _ => fake_image(FAKE_SIDE).write_png(&golden_of(name)).unwrap(),
                }
            }
        }
        let sandbox = |scene: &Scene| {
            let mut command = fake(scene.name.strip_prefix("fake-").expect("a fake"));
            command.env("SAPPHIRE_LOG", "warn");
            command
        };
        let failures = run_scenes(&selected, &paths, mode, timeout, &sandbox).unwrap();
        let expected_failures: Vec<_> =
            expected.iter().filter(|(_, status)| !matches!(*status, "updated" | "ok")).collect();
        assert_eq!(failures.len(), expected_failures.len(), "{failures:#?}");
        for (failure, &&(name, status)) in failures.iter().zip(&expected_failures) {
            let unreadable = match name {
                "fake-wrong-size-golden" => Some("size mismatch: the golden is (16, 16), the capture (8, 8)"),
                "fake-corrupt-golden" => Some("not a PNG this harness reads"),
                "fake-truncated" => Some("not a PNG this harness reads"),
                _ => None,
            };
            if status == "timed-out" {
                assert!(failure.starts_with(&format!("{name}: timed out after 3 s")), "{failure}");
            } else if name == "fake-missing-capture" {
                assert!(failure.contains("fake-missing-capture.png"), "{failure}");
                assert!(!golden_of(name).exists());
            } else if name == "fake-missing-count" {
                assert!(failure.contains("missing or invalid first_use"), "{failure}");
                assert!(mode == Mode::Compare || !golden_of(name).exists());
            } else if let Some(why) = unreadable {
                assert!(mode == Mode::Compare || !golden_of(name).exists(), "{name} became a golden");
                assert!(failure.starts_with(&format!("{name}: ")) && failure.contains(why), "{failure}");
                // The capture is kept, bytes as the sandbox wrote them, and the failure says where.
                let kept = paths.out.join(format!("{name}.vulkan-lavapipe.actual.png"));
                assert!(failure.contains(&kept.display().to_string()), "{failure}");
                assert_eq!(
                    fs::read(&kept).unwrap(),
                    fs::read(paths.out.join(format!("{name}.png"))).unwrap()
                );
            } else {
                assert!(failure.starts_with(&format!("{name}: the sandbox failed")), "{failure}");
                assert!(failure.contains("failing now"), "{failure}");
            }
            if name == "fake-stall" {
                assert!(failure.contains("stalling now"), "{failure}");
                // Its log is kept, all of it, including more output than a pipe holds.
                let log = fs::read_to_string(paths.out.join("fake-stall.log")).unwrap();
                assert!(
                    log.contains("stdout line 999")
                        && log.contains("stderr line 999")
                        && log.contains("stalling now")
                );
            }
        }
        // Every run goes on to a scene that writes far more than a pipe holds and finishes.
        assert!(paths.goldens.join("fake-chatty.vulkan-lavapipe.png").is_file());
        let log = fs::read_to_string(paths.out.join("fake-chatty.log")).unwrap();
        assert!(log.contains("stdout line 1999") && log.contains("stderr line 1999"));

        // Timings cover every scene in order, with the original real-time deadline and slack.
        let timings = fs::read_to_string(paths.out.join("timings.json")).unwrap();
        let entries: Vec<&str> = timings.lines().filter(|line| line.contains("\"scene\"")).collect();
        assert_eq!(entries.len(), 1 + expected.len(), "{timings}");
        // The one left out is there, as that and not as passed, on no family.
        let left_out = r#""scene": "fake-phone", "cook": "mobile", "family": null, "seconds": 0.000, "status": "left-out""#;
        assert!(entries[0].contains(left_out), "{timings}");
        assert!(!paths.out.join("fake-phone.log").exists(), "it never started");
        for (entry, &(scene, status)) in entries[1..].iter().zip(expected) {
            assert!(entry.contains(&format!("\"scene\": \"{scene}\"")), "{entry}");
            assert!(entry.contains(&format!("\"status\": \"{status}\"")), "{entry}");
            assert!(entry.contains("\"cook\": \"desktop\""), "{entry}");
            assert!(entry.contains("\"family\": \"vulkan-lavapipe\""), "{entry}");
            let seconds: f64 = entry
                .split("\"seconds\": ")
                .nth(1)
                .and_then(|rest| rest.split(',').next())
                .unwrap()
                .parse()
                .unwrap();
            if status == "timed-out" {
                assert!((3.0..8.0).contains(&seconds), "{entry}");
            }
        }

        // No crash monitor outlives its sandbox: each observed its lifeline closing.
        let clock = Stopwatch::start();
        for scene in &scenes {
            let marker = paths.out.join(format!("{}.monitor-exited", scene.name));
            while !marker.is_file() {
                assert!(clock.elapsed() < Duration::from_secs(30), "{}'s monitor still runs", scene.name);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
