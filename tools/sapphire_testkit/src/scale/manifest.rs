//! The batch's manifest, `bench/scale.ron` (M5 Z1): every run the batch makes, as data, and the plan it makes of
//! them: one unit for each run, tier, variant and round, packed into sittings no longer than a whole-machine hold.
//! The document's own comments say what each field means to someone adding a run.

use std::collections::{BTreeMap, BTreeSet};

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use serde::Deserialize;

/// The manifest as written.
#[derive(Debug, Deserialize, TypePath)]
#[type_path = "sapphire::testkit"]
#[serde(deny_unknown_fields)]
pub struct ScaleBench {
    /// The exact document that selected a batch, including arguments and limits.
    #[serde(skip)]
    pub(super) digest: String,
    /// The report's heading: "Benches at scale" unless it says otherwise (M6 B9's probes, `bench/probes.ron`).
    #[serde(default)]
    pub title: Option<String>,
    /// The benchmark preset the district's runs mount (`cargo xtask bench-content --preset`).
    pub preset: String,
    /// Replay lengths by file name. Older manifests omit them and price the requested frames only.
    #[serde(default)]
    pub replay_ticks: BTreeMap<String, u32>,
    /// Rounds of each run, unless the run says otherwise.
    pub rounds: u32,
    /// The longest a sitting may plan, in seconds, by its units' stated lengths: one whole-machine hold.
    pub sitting_seconds: u32,
    /// The machine's one-minute load above which, as a sitting's first timed unit started, its round is void: the
    /// machine wasn't quiet. 8 is what a sitting waits for (`slot --load 8`): the 410 timed units recorded for M6
    /// started at 6.5 or under (2.1 at the median, 5.0 at p95), and a machine with a build on it reads 13 or more.
    /// A bench's own threads lift the load it leaves, so a unit's end, and the start of the unit after it, are held
    /// to its kind's limit instead, which `bench-scale calibrate` writes into the batch's folder once the
    /// calibrating sittings have run (M6 Z3, [`super::limits`]).
    pub load_bound: f32,
    /// The highest end load a calibrating sitting may read for the limit it sets to be trusted (M6 Z3): what a
    /// machine with a build on it reads. A limit whose highest end is over it is suspect, and the report fails while
    /// it stands ([`super::limits`]).
    #[serde(default = "thirteen")]
    pub load_limit_ceiling: f32,
    /// What the batch can't measure yet, each said once at the top of the report: a run that closes one takes
    /// its line out.
    #[serde(default)]
    pub gaps: Vec<String>,
    /// Where the batch measures an exit test otherwise than its words say, by a ruling: each said in a line of
    /// its own beside the verdicts.
    #[serde(default)]
    pub deviations: Vec<String>,
    /// The tiers, in the order the batch runs them.
    pub tiers: Vec<Tier>,
    /// The runs, in the order each tier's sittings run them.
    pub runs: Vec<Run>,
    /// The devices a run may name to walk there in place of this Mac (M5 Z2).
    #[serde(default)]
    pub devices: Vec<Device>,
}

/// A device beside this Mac that a run walks on (M5 Z2): the iOS Simulator or the Android emulator, which
/// `cargo xtask bench-scale device --platform <name>` boots, installs a bundle on, walks and shuts down.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    /// `ios-sim` or `android`, as `bench-scale device --platform` takes it: its units' and logs' part.
    pub name: String,
    /// What it is, in the report's words.
    pub about: String,
    /// The benchmark preset whose district its bundle carries, in place of the manifest's: a phone's bundle
    /// holds the district whole, so the `budget` one's gigabytes don't go on a device.
    pub preset: String,
}

impl Versioned for ScaleBench {
    /// 1: M5 Z1.
    const VERSION: u32 = 1;
}

/// A tier, as the batch runs it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tier {
    /// The sandbox's `--tier`.
    pub name: String,
    /// The sandbox's `--size`, unless a run gives its own.
    pub size: String,
    pub cook: Cook,
    /// Frames of a whole lap of the district's tour at this tier's steps a frame: what `Frames::Lap` means.
    pub lap: u32,
    /// The fixed steps a timed frame takes at the tier's rate: two on Mobile-Low, at 30 frames a second (M6 Z3).
    /// What a walk covers: a frame there goes twice as far along its rail. A walk that only counts
    /// (`--draw-every`) takes one a frame on every tier.
    #[serde(default = "one")]
    pub steps: u32,
    /// What the bench draws a second on this machine at this tier, for planning only: frames over this give a
    /// unit's stated length.
    pub frames_a_second: u32,
    /// Seconds a unit takes before its first frame: the load and the warm-up.
    pub startup_seconds: u32,
    /// Spec §3.1's memory budget for the tier, in MiB (its RAM on a desktop, the whole on a phone): what exit test
    /// 2 holds the process's most to. None judges nothing.
    #[serde(default)]
    pub memory_mib: Option<u32>,
    /// The ambient characters exit test 6 asks the district to hold on the tier (m5-plan §1: 60 on a desktop, 30
    /// on a phone). None judges nothing.
    #[serde(default)]
    pub crowd: Option<u32>,
}

/// [`Tier::steps`] of a tier at the simulation's own rate.
fn one() -> u32 {
    1
}

/// The speed a zone walk goes at where its argument gives none, in metres a second: the player's run
/// (`--zone-walk`, which the sandbox's manifest test holds this to).
pub const WALK_SPEED: f64 = 6.0;

/// Which cook a tier mounts.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Cook {
    Desktop,
    Mobile,
}

impl Cook {
    pub fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
        }
    }
}

/// How many frames a run's bench measures in each phase.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
pub enum Frames {
    /// A lap of the tour at the tier's steps a frame ([`Tier::lap`]).
    Lap,
    /// A zone walk measured in fixed simulation steps, independent of frame rate.
    Steps(u32),
    /// This many frames, independent of route.
    Count(u32),
}

/// What a run's logs are read for: which of the report's tables it fills.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Read {
    /// §3.2's rows, from the bench's `cpu` phase.
    Cpu,
    /// §3.3's rows, from its `gpu` phase.
    Gpu,
    /// What a frame submits, against §3.4.
    Counts,
    /// The process's memory and the pools through the walk, against §3.1, and the load's time.
    Memory,
    /// The texture streamer and admission, exit test 2.
    Streaming,
    /// A zone trip's steps and the mesh pool's floor after it.
    Trips,
    /// The characters' rows, exit test 5.
    Cast,
    /// What the load built and what its frames built: exit test 7, by counts.
    Pipelines,
}

/// One variant of a pair: its name and the arguments it adds.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Variant {
    pub name: String,
    pub args: Vec<String>,
    /// Another cook of the same content to mount, beside the tier's: its folder is the tier's cook's with
    /// `-<content>` (`desktop-no-cell-levels`, M5 Z2), which `cargo xtask bench-scale prepare` makes. `None`
    /// mounts the tier's.
    #[serde(default)]
    pub content: Option<String>,
}

impl Variant {
    /// The content folder this variant mounts, given the tier's.
    pub fn content_dir(&self, tier: &std::path::Path) -> std::path::PathBuf {
        match &self.content {
            None => tier.to_owned(),
            Some(beside) => {
                let name =
                    tier.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                tier.with_file_name(format!("{name}-{beside}"))
            }
        }
    }
}

/// One run of the batch.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// Its name, lowercase letters, digits and hyphens: its logs' stem.
    pub name: String,
    /// What it measures, in the report's words.
    pub about: String,
    /// The sandbox's arguments, after `--tier` and `--size`. `{replays}` is the batch's prepared replays'
    /// folder.
    pub args: Vec<String>,
    /// Arguments one tier adds, by its name.
    #[serde(default)]
    pub tier_args: BTreeMap<String, Vec<String>>,
    pub frames: Frames,
    /// The bench's phases of `frames`: 3 for a walk or a fight (cold, CPU, GPU), 1 for a plain bench.
    #[serde(default = "three")]
    pub phases: u32,
    /// The tiers it runs on: every tier if empty.
    #[serde(default)]
    pub tiers: Vec<String>,
    /// Its own `--size`, in place of the tier's (a package's script that drew at another size).
    #[serde(default)]
    pub size: Option<String>,
    pub read: Vec<Read>,
    /// A pair's (or more) variants, whose rounds alternate their order; none for a run of one.
    #[serde(default)]
    pub variants: Vec<Variant>,
    /// Whether the unit writes every frame to `<unit>.csv` (`--bench-trace`): the 99th percentiles the bench's
    /// rows don't log, and a trip's last frames.
    #[serde(default)]
    pub trace: bool,
    /// The rows a pair's table shows, and the phone session's table of a run this Mac doesn't time: each a bench row,
    /// a count row or a plain bench's field.
    #[serde(default)]
    pub rows: Vec<String>,
    /// Its rounds, in place of the manifest's.
    #[serde(default)]
    pub rounds: Option<u32>,
    /// Whether it's timed, and so planned into sittings. A run of counts alone (`--draw-every`) isn't: it runs
    /// in an ordinary slot (`run --counts`), and its rounds must count the same, unless it's paced
    /// ([`Run::paced`]): a walk at a frame's time is timed work, planned into sittings, though read as counts.
    #[serde(default = "yes")]
    pub timed: bool,
    /// The baseline's run it stands beside, by name, read from the baseline's folder for the same tier.
    #[serde(default)]
    pub beside: Option<String>,
    /// The exit tests (m5-plan §1) it is read for.
    #[serde(default)]
    pub serves: Vec<u32>,
    /// What it stands in for, where the exit test's own run can't be made yet: the report prints its rows as
    /// "not measured as written", never as a pass.
    #[serde(default)]
    pub stands_in: Option<String>,
    /// The devices it walks on, by name, in place of this Mac (M5 Z2): such a run is of counts alone, has no
    /// variants, and only `bench-scale device` runs it, its units apart from the batch's.
    #[serde(default)]
    pub devices: Vec<String>,
    /// The packages (docs/m6-plan.md's IDs, `P1`, `J5`) whose "Measure first" or "Kill if" reads it (M6 B9): the
    /// report lists each package's runs, which spec §3.9 gives its go or kill from.
    #[serde(default)]
    pub settles: Vec<String>,
    /// The rows, timed or counted, every complete round must have read above nothing on every tier it runs on: a
    /// run whose subject stopped drawing fails on them, where "not exercised" would otherwise judge nothing (M6
    /// Z3).
    #[serde(default)]
    pub exercised: Vec<String>,
    /// The lines docs/m6-plan.md's exit tests state for this run in their own words, judged on the Mac Studio
    /// through the reference (M6 Z3): each in place of the bench's budget for its row.
    #[serde(default)]
    pub lines: Vec<Stated>,
    /// Holds each of M6's new rows, which carry only a proposal (spec §3.2's and §3.3's), to this many times it
    /// (M6 Z3): exit test 11's "each new row is within 1.5× its proposal".
    #[serde(default)]
    pub proposals: Option<f64>,
    /// The arm the others are read against, whose rounds' spread says what a difference must pass (M6 Z3): the one
    /// named `off` or `base`, else the first, unless the run says so here.
    #[serde(default)]
    pub base: Option<String>,
    /// What proves the run's subject drew (M6 Z3): below any of these the report prints "not seen" in place of its
    /// times, since a probe whose subject isn't in its frames reads near nothing whatever the subject costs.
    #[serde(default)]
    pub seen: Vec<Seen>,
    /// Why no count can prove it, for a probe without one: every probe has `seen` or says why here.
    #[serde(default)]
    pub unseen: Option<String>,
    /// The frames on a tier whose walk would reach its rail's end before [`Run::frames`] of them, in place of it
    /// (M6 Z3).
    #[serde(default)]
    pub tier_frames: BTreeMap<String, u32>,
    /// For a walk that ends before its last frame on purpose, why it stands there: at the lake's shore, looking at
    /// what it measures. Without it the manifest refuses a walk that outlasts its rail, and the report fails one
    /// whose frames stood still (M6 Z3).
    #[serde(default)]
    pub stands: Option<String>,
    /// By tier, the counting run of this manifest that drew this run's frames with a count a timed frame can't carry
    /// (`--measure-pixels`), which `seen`'s rows marked `counted` and [`Run::share`] read. A phone's may be a
    /// desktop's run at the phone's shape, where only the desktops count the row.
    #[serde(default)]
    pub counted_by: BTreeMap<String, String>,
    /// For a probe whose subject is less of its frame than its budget's row is for: what its differences are scaled
    /// by, beside the raw ones.
    #[serde(default)]
    pub share: Option<Share>,
}

/// The least a count row must reach for a run's subject to have drawn (M6 Z3).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seen {
    /// Where the count proves a GPU pass ran, require its timing in the same round.
    #[serde(default)]
    pub timing: Option<String>,
    /// A count row of the bench's (`count row`), by name.
    pub row: String,
    /// The arm that must show it; every arm where none is named.
    #[serde(default)]
    pub arm: Option<String>,
    /// The least it must read, in every round, on every tier it judges but those `tier_least` names.
    pub least: u64,
    #[serde(default)]
    pub tier_least: BTreeMap<String, u64>,
    /// The tiers it judges, by name; every tier the run is on where empty (M6 line 52). For a row some tier's walk
    /// can't make: on Mobile-Low the forest walk is past the field's cap on every frame, which ends each fade the
    /// frame it starts, so `field chunks fading` reads 0 there and `field fades over the cap` says the switch took.
    /// Each tier the run is on is judged by at least one of its `seen`.
    #[serde(default)]
    pub tiers: Vec<String>,
    /// Which of the phase's figures must reach it: the median, unless the subject is in fewer frames.
    #[serde(default)]
    pub at: SeenAt,
    /// Whether it's read from the counting run [`Run::counted_by`] names, not from the run's own rounds.
    #[serde(default)]
    pub counted: bool,
}

impl Seen {
    /// The least on `tier`.
    pub fn least_on(&self, tier: &str) -> u64 {
        self.tier_least.get(tier).copied().unwrap_or(self.least)
    }

    /// Whether it judges `tier` ([`Seen::tiers`]).
    pub fn judges(&self, tier: &str) -> bool {
        self.tiers.is_empty() || self.tiers.iter().any(|named| named == tier)
    }
}

/// The figure of a count row's phase [`Seen`] holds.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
pub enum SeenAt {
    #[default]
    P50,
    P95,
    Worst,
}

impl SeenAt {
    pub fn name(self) -> &'static str {
        match self {
            Self::P50 => "p50",
            Self::P95 => "p95",
            Self::Worst => "its most",
        }
    }
}

/// How much of its budget row's subject a probe's frames hold, by a count (M6 Z3): water in a fifth of the frame where
/// the row is for two fifths. Its factor is `row` over `part` in `whole`, never a figure worked from the camera.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Share {
    /// What is counted, in the report's words: "the trace's pixels on water".
    pub of: String,
    /// The share the budget's row is for, in percent (spec §3.3).
    pub row: f64,
    /// The count row of the subject, at its median: from the run [`Run::counted_by`] names, or where it names none,
    /// from the arm that isn't the base.
    pub part: String,
    /// The count row it is a share of, beside it.
    #[serde(default)]
    pub whole: Option<String>,
    /// Or, where it is a share of a cap, the cap by tier.
    #[serde(default)]
    pub cap: BTreeMap<String, u64>,
}

/// A line an exit test of docs/m6-plan.md states for a run's timed row, read at p95 on each valid round, of which
/// it needs two (M6 Z3).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stated {
    /// The exit test that states it, by docs/m6-plan.md §1's number.
    pub test: u32,
    pub row: String,
    /// The arm it's stated for, by name; every arm of a pair where none is named.
    #[serde(default)]
    pub arm: Option<String>,
    /// The arm whose figure is taken off in the same round, where the line is on what `arm` adds.
    #[serde(default)]
    pub less: Option<String>,
    /// The line in ms, by tier: a tier not named has none.
    pub ms: BTreeMap<String, f64>,
    /// How many times `ms` the test allows ("within 1.5×"): once, unless it says so.
    #[serde(default = "once")]
    pub times: f64,
}

impl Stated {
    /// The line on `tier`, in ms.
    pub fn on(&self, tier: &str) -> Option<f64> {
        self.ms.get(tier).map(|ms| ms * self.times)
    }
}

fn once() -> f64 {
    1.0
}

fn three() -> u32 {
    3
}

fn thirteen() -> f32 {
    13.0
}

fn yes() -> bool {
    true
}

/// One sandbox run of the batch: a run on a tier, one variant, one round, on this Mac or a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    /// `<run>.<tier>[.<variant>][.<device>].r<round>`: its logs' stem.
    pub name: String,
    pub run: usize,
    pub tier: usize,
    pub variant: Option<usize>,
    /// The device it walks on, by its index in [`ScaleBench::devices`]; `None` on this Mac.
    pub device: Option<usize>,
    pub round: u32,
    /// Its stated length, in whole seconds.
    pub seconds: u32,
}

/// A sitting: units in order, each tier's and kind's alone, their stated lengths within
/// [`ScaleBench::sitting_seconds`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sitting {
    pub tier: usize,
    pub kind: Kind,
    pub units: Vec<Unit>,
    /// Whether it is its tier and kind's first, which the plan puts ahead of the rest: the end loads of its units
    /// set the kind's load limit on its tier (`bench-scale calibrate`, M6 Z3). Its rounds count like any other's.
    pub calibrates: bool,
}

/// What kind of load a run puts on the machine (M6 Z3): a fight's simulation and a nature zone's foliage, water and
/// weather lift the load a unit leaves more than a walk of the district does, so each has its own limit on each
/// tier ([`super::limits`]), and a sitting holds one kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, Deserialize)]
pub enum Kind {
    /// A run that plays a fight: an arena's, or a replay's.
    Fights,
    /// A walk or stand in the nature zone.
    Nature,
    /// Everything else: the district's walks and stands, the interface, the look-dev stage.
    Rest,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Fights => "fights",
            Self::Nature => "nature",
            Self::Rest => "the rest",
        }
    }
}

impl Sitting {
    pub fn seconds(&self) -> u32 {
        self.units.iter().map(|unit| unit.seconds).sum()
    }
}

/// Settings a smoke run changes: every run's frames and size, so the whole batch proves it starts in minutes.
#[derive(Clone, Copy, Debug)]
pub struct Smoke {
    pub frames: u32,
    pub size: &'static str,
}

/// The smoke run's: 200 frames at 320×180.
pub const SMOKE: Smoke = Smoke { frames: 200, size: "320x180" };

impl ScaleBench {
    /// The manifest in `text`, checked whole: the first problem found, as words.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut manifest: Self = sapphire_serialize::from_ron(text).map_err(|error| error.to_string())?;
        manifest.digest = blake3::hash(text.as_bytes()).to_string();
        manifest.check()?;
        Ok(manifest)
    }

    fn check(&self) -> Result<(), String> {
        let name_ok = |name: &str| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        };
        if self.rounds == 0
            || self.sitting_seconds == 0
            || !self.load_bound.is_finite()
            || self.load_bound <= 0.0
            || !self.load_limit_ceiling.is_finite()
            || self.load_limit_ceiling < self.load_bound
        {
            return Err(
                "rounds, sitting_seconds and load_bound must be above 0, and load_limit_ceiling at least load_bound; both bounds finite"
                    .into(),
            );
        }
        if self.tiers.is_empty() || self.runs.is_empty() {
            return Err("the manifest lists no tier or no run".into());
        }
        let mut tiers = BTreeSet::new();
        for tier in &self.tiers {
            if !tiers.insert(tier.name.as_str()) {
                return Err(format!("tier {:?} is listed twice", tier.name));
            }
            if tier.lap == 0 || tier.steps == 0 || tier.frames_a_second == 0 || size(&tier.size).is_none() {
                return Err(format!(
                    "tier {:?}: a lap, steps per frame, a rate and a size <width>x<height> are needed",
                    tier.name
                ));
            }
        }
        let mut runs = BTreeSet::new();
        for run in &self.runs {
            let what = format!("run {:?}", run.name);
            if !name_ok(&run.name) || !runs.insert(run.name.as_str()) {
                return Err(format!("{what}: names are lowercase letters, digits and hyphens, each once"));
            }
            if let Some(unknown) =
                run.tiers.iter().chain(run.tier_args.keys()).find(|name| !tiers.contains(name.as_str()))
            {
                return Err(format!("{what} names the tier {unknown:?}, which the manifest doesn't list"));
            }
            if let Some(owned) = run.arguments().flatten().find(|arg| RUNNER_FLAGS.contains(&flag(arg))) {
                return Err(format!("{what}: {owned} is the runner's: the tier, `size` or `frames` give it"));
            }
            // Time and wait limits are per tier. All arms of a pair share that pace.
            if run.variants.iter().any(|v| v.args.iter().any(|arg| flag(arg) == PACE_FLAG)) {
                return Err(format!("{what}: set {PACE_FLAG} on the run or tier, not a variant"));
            }
            if !self.replay_ticks.is_empty()
                && let Some(file) = run.replay()
                && self.replay_ticks.get(file).is_none_or(|ticks| *ticks == 0)
            {
                return Err(format!("{what}: missing or empty replay length for {file}"));
            }
            if run.read.is_empty() {
                return Err(format!("{what} is read for nothing"));
            }
            if run.phases == 0
                || run.rounds == Some(0)
                || matches!(run.frames, Frames::Count(0) | Frames::Steps(0))
            {
                return Err(format!("{what}: phases, rounds and frames must be above 0"));
            }
            if matches!(run.frames, Frames::Steps(_))
                && (!run.args.iter().any(|arg| arg == "--zone-walk")
                    || !run.tier_frames.is_empty()
                    || run
                        .tier_args
                        .values()
                        .chain(run.variants.iter().map(|arm| &arm.args))
                        .flatten()
                        .any(|arg| arg == "--draw-every"))
            {
                return Err(format!(
                    "{what}: Steps needs a zone walk with one draw policy and no frame override"
                ));
            }
            if let Some(tier) =
                self.tiers.iter().find(|tier| run.on(&tier.name) && run.pace(&tier.name) == Some(0))
            {
                return Err(format!("{what}: {PACE_FLAG} on {} takes frames a second above 0", tier.name));
            }
            if run.size.as_deref().is_some_and(|text| size(text).is_none()) {
                return Err(format!("{what}: its size isn't <width>x<height>"));
            }
            let mut variants = BTreeSet::new();
            if run.variants.len() == 1
                || run.variants.iter().any(|variant| {
                    !name_ok(&variant.name)
                        || !variants.insert(&variant.name)
                        || variant.content.as_deref().is_some_and(|content| !name_ok(content))
                })
            {
                return Err(format!("{what}: a pair has two variants or more, each named once"));
            }
            if !run.rows.is_empty() && run.variants.is_empty() && run.timed {
                return Err(format!(
                    "{what}: `rows` are a pair's table, or what the phone session reads of a run this Mac doesn't \
                     time, and it is neither"
                ));
            }
            if let Some(package) = run.settles.iter().find(|package| !package_ok(package)) {
                return Err(format!("{what} settles {package:?}: a package is the plan's ID, `P1` or `A5a`"));
            }
            let arm = |name: &Option<String>| {
                name.as_ref().is_none_or(|name| run.variants.iter().any(|variant| variant.name == *name))
            };
            if !arm(&run.base) {
                return Err(format!("{what}: its base {:?} isn't one of its variants", run.base));
            }
            if run.proposals.is_some_and(|times| !(times.is_finite() && times > 0.0)) {
                return Err(format!(
                    "{what}: `proposals` is how many times a proposal a row may read, above 0"
                ));
            }
            if let Some(tier) = run.tier_frames.iter().find(|(tier, frames)| !run.on(tier) || **frames == 0) {
                return Err(format!(
                    "{what}: `tier_frames` gives {tier:?}: frames above 0, on a tier it is on"
                ));
            }
            if run.stands.as_deref().is_some_and(|why| why.trim().is_empty()) {
                return Err(format!("{what}: `stands` says why its walk ends before its last frame"));
            }
            if !run.seen.is_empty() && run.unseen.is_some() {
                return Err(format!("{what} has `seen` and says why it has none"));
            }
            if run.unseen.as_deref().is_some_and(|why| why.trim().is_empty()) {
                return Err(format!("{what}: `unseen` says why no count proves its subject drew"));
            }
            for seen in &run.seen {
                if !arm(&seen.arm) {
                    return Err(format!("{what}: its `seen` {:?} names an arm it doesn't have", seen.row));
                }
                // A run of one arm is read on its own rounds alone, so a counted row would be read nowhere and pass
                // unseen (after M6 Z3's review): only a pair's report reads its counting run.
                if seen.counted && run.variants.is_empty() {
                    return Err(format!(
                        "{what}: its `seen` {:?} is counted, which only a pair reads; a run of one arm proves its \
                         subject on its own rounds",
                        seen.row
                    ));
                }
                // A tier of the manifest's that the run is on: `on` alone holds any name for a run on every tier.
                let runs_on = |tier: &str| tiers.contains(tier) && run.on(tier);
                if seen.least == 0
                    || (seen.tier_least.iter())
                        .any(|(tier, least)| !runs_on(tier) || !seen.judges(tier) || *least == 0)
                {
                    return Err(format!(
                        "{what}: its `seen` {:?} needs a least above 0, on tiers the run is on and it judges",
                        seen.row
                    ));
                }
                let mut judged = BTreeSet::new();
                if let Some(tier) =
                    seen.tiers.iter().find(|tier| !runs_on(tier) || !judged.insert(tier.as_str()))
                {
                    return Err(format!(
                        "{what}: its `seen` {:?} judges {tier:?}: each of its `tiers` once, a tier the run is on",
                        seen.row
                    ));
                }
            }
            let mine: Vec<&str> =
                self.tiers.iter().map(|tier| tier.name.as_str()).filter(|tier| run.on(tier)).collect();
            if !run.seen.is_empty()
                && let Some(tier) = mine.iter().find(|tier| !run.seen.iter().any(|seen| seen.judges(tier)))
            {
                return Err(format!("{what}: no `seen` judges {tier}, which it runs on"));
            }
            for (tier, by) in &run.counted_by {
                let counts = self.runs.iter().any(|other| {
                    other.name == *by && !other.timed && other.variants.is_empty() && other.devices.is_empty()
                });
                if !mine.contains(&tier.as_str()) || !counts {
                    return Err(format!(
                        "{what}: `counted_by` gives each of its tiers a counting run of one arm, and {tier:?} has {by:?}"
                    ));
                }
            }
            // A tier needs a counting run where a counted `seen` judges it, or where the run names one for any tier.
            let uncounted = mine.iter().find(|tier| {
                !run.counted_by.contains_key(**tier)
                    && (run.seen.iter().any(|seen| seen.counted && seen.judges(tier))
                        || !run.counted_by.is_empty())
            });
            if let Some(tier) = uncounted {
                return Err(format!("{what}: `counted_by` names no counting run for {tier}"));
            }
            if let Some(share) = &run.share {
                let capped = mine.iter().all(|tier| share.cap.get(*tier).is_some_and(|cap| *cap > 0));
                if !(share.row.is_finite() && share.row > 0.0 && share.row <= 100.0)
                    || share.whole.is_some() == capped
                {
                    return Err(format!(
                        "{what}: its `share` is of a percentage above 0, its part counted against a `whole` row or a \
                         `cap` on every tier"
                    ));
                }
            }
            for line in &run.lines {
                if !arm(&line.arm) || !arm(&line.less) || line.less.is_some() && line.arm.is_none() {
                    return Err(format!("{what}: its line on {:?} names an arm it doesn't have", line.row));
                }
                if line.ms.is_empty()
                    || line.ms.keys().any(|tier| !tiers.contains(tier.as_str()) || !run.on(tier))
                    || line.ms.values().chain([&line.times]).any(|value| !(value.is_finite() && *value > 0.0))
                {
                    return Err(format!(
                        "{what}: its line on {:?} needs a figure above 0 for each tier it names, each one the run \
                         is on",
                        line.row
                    ));
                }
            }
        }
        for run in &self.runs {
            if let Some(beside) = &run.beside
                && !runs.contains(beside.as_str())
            {
                return Err(format!("run {:?} stands beside {beside:?}, which isn't a run", run.name));
            }
        }
        let mut devices = BTreeSet::new();
        for device in &self.devices {
            if !name_ok(&device.name) || !devices.insert(device.name.as_str()) {
                return Err(format!(
                    "device {:?}: names are lowercase letters, digits and hyphens, each once",
                    device.name
                ));
            }
        }
        for run in self.runs.iter().filter(|run| !run.devices.is_empty()) {
            if let Some(unknown) = run.devices.iter().find(|name| !devices.contains(name.as_str())) {
                return Err(format!(
                    "run {:?} walks on {unknown:?}, which the manifest doesn't list",
                    run.name
                ));
            }
            if run.timed || !run.variants.is_empty() || run.beside.is_some() {
                return Err(format!(
                    "run {:?} walks on a device: it is of counts alone (`timed: false`), with no variants and \
                     nothing beside it, since a device's time is never read",
                    run.name
                ));
            }
        }
        // Each unit fits a sitting.
        for unit in self.units(None).into_iter().chain(self.counting(None)) {
            if unit.seconds > self.sitting_seconds {
                return Err(format!(
                    "{} states {} s, past a sitting's {} s: give it fewer frames",
                    unit.name, unit.seconds, self.sitting_seconds
                ));
            }
        }
        Ok(())
    }

    /// The report's heading.
    pub fn title(&self) -> &str {
        self.title.as_deref().unwrap_or("Benches at scale")
    }

    /// Each package a run settles, with the runs that settle it, in the runs' order.
    pub fn packages(&self) -> BTreeMap<&str, Vec<&str>> {
        let mut packages: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for run in &self.runs {
            for package in &run.settles {
                packages.entry(package.as_str()).or_default().push(run.name.as_str());
            }
        }
        packages
    }

    /// The tier called `name`.
    pub fn tier(&self, name: &str) -> Option<&Tier> {
        self.tiers.iter().find(|tier| tier.name == name)
    }

    /// The run called `name`.
    pub fn run(&self, name: &str) -> Option<&Run> {
        self.runs.iter().find(|run| run.name == name)
    }

    /// The device called `name`, by its index.
    pub fn device(&self, name: &str) -> Option<usize> {
        self.devices.iter().position(|device| device.name == name)
    }

    /// Every unit that walks on device `device` (by its index), on the tiers `tiers` names (every tier its runs
    /// are on, when empty), in the batch's order: rounds, then tiers, then runs.
    pub fn on_device(&self, device: usize, tiers: &[String], smoke: Option<Smoke>) -> Vec<Unit> {
        let name = &self.devices[device].name;
        let walks: Vec<(usize, &Run)> =
            self.runs.iter().enumerate().filter(|(_, run)| run.devices.contains(name)).collect();
        let most = walks.iter().map(|(_, run)| self.rounds_of(run)).max().unwrap_or(0);
        let mut units = Vec::new();
        for round in 1..=most {
            for (tier_index, tier) in self.tiers.iter().enumerate() {
                if !tiers.is_empty() && !tiers.contains(&tier.name) {
                    continue;
                }
                for &(run_index, run) in &walks {
                    if round > self.rounds_of(run) || !run.on(&tier.name) {
                        continue;
                    }
                    units.push(Unit {
                        name: unit_name(run, tier, None, Some(name), round),
                        run: run_index,
                        tier: tier_index,
                        variant: None,
                        device: Some(device),
                        round,
                        seconds: self.seconds(run, tier, smoke),
                    });
                }
            }
        }
        units
    }

    /// Every unit, this Mac's (timed and counting) and every device's: what the report reads.
    pub fn every_unit(&self, smoke: Option<Smoke>) -> Vec<Unit> {
        let devices = (0..self.devices.len()).flat_map(|device| self.on_device(device, &[], smoke));
        self.units(smoke).into_iter().chain(self.counting(smoke)).chain(devices).collect()
    }

    fn rounds_of(&self, run: &Run) -> u32 {
        run.rounds.unwrap_or(self.rounds)
    }

    /// Every timed unit in the order it runs: rounds, then tiers, then runs; a pair's variants in their order on
    /// odd rounds and the other way on even ones, so neither always goes first.
    pub fn units(&self, smoke: Option<Smoke>) -> Vec<Unit> {
        self.ordered(smoke, true)
    }

    /// Every unit of counts alone, in the same order.
    pub fn counting(&self, smoke: Option<Smoke>) -> Vec<Unit> {
        self.ordered(smoke, false)
    }

    fn ordered(&self, smoke: Option<Smoke>, timed: bool) -> Vec<Unit> {
        let most = self.runs.iter().map(|run| self.rounds_of(run)).max().unwrap_or(0);
        let mut units = Vec::new();
        for round in 1..=most {
            for (tier_index, tier) in self.tiers.iter().enumerate() {
                for (run_index, run) in self.runs.iter().enumerate() {
                    if (run.timed || run.pace(&tier.name).is_some()) != timed
                        || round > self.rounds_of(run)
                        || !run.on(&tier.name)
                        || !run.devices.is_empty()
                    {
                        continue;
                    }
                    let seconds = self.seconds(run, tier, smoke);
                    let mut variants: Vec<Option<usize>> = if run.variants.is_empty() {
                        vec![None]
                    } else {
                        (0..run.variants.len()).map(Some).collect()
                    };
                    if round % 2 == 0 {
                        variants.reverse();
                    }
                    for variant in variants {
                        units.push(Unit {
                            name: unit_name(run, tier, variant, None, round),
                            run: run_index,
                            tier: tier_index,
                            variant,
                            device: None,
                            round,
                            seconds,
                        });
                    }
                }
            }
        }
        units
    }

    /// The walks that outlast their rail on a tier without saying why ([`Run::stands`]), each in words (M6 Z3):
    /// the frames past a rail's end all draw its last view, and the median is that view's. `rails` gives each
    /// rail's length in metres; a walk on one it doesn't know is named too.
    pub fn outlasted(&self, rails: &BTreeMap<String, f64>) -> Vec<String> {
        let mut found = Vec::new();
        for (run, tier) in self.runs.iter().flat_map(|run| self.tiers.iter().map(move |tier| (run, tier))) {
            if run.stands.is_some() || !run.on(&tier.name) {
                continue;
            }
            let own = run.tier_args.get(&tier.name).map_or(&[][..], Vec::as_slice);
            let arms: Vec<&[String]> = match run.variants.as_slice() {
                [] => vec![&[]],
                variants => variants.iter().map(|variant| variant.args.as_slice()).collect(),
            };
            for arm in arms {
                let layers = [run.args.as_slice(), own, arm];
                let Some(walk) = layers.iter().rev().find_map(|args| value(args, "--zone-walk")) else {
                    continue;
                };
                let (rail, speed) = walk.split_once(':').map_or((walk, None), |(rail, speed)| {
                    (rail, Some(speed.parse::<f64>().unwrap_or(f64::INFINITY)))
                });
                let counts = layers.iter().any(|args| value(args, "--draw-every").is_some());
                let steps =
                    u64::from(self.frames(run, tier, None)) * u64::from(if counts { 1 } else { tier.steps });
                let walked = steps as f64 * speed.unwrap_or(WALK_SPEED) / 60.0;
                let length = rails.get(rail).copied().unwrap_or(0.0);
                if walked > length + 0.01 {
                    found.push(format!(
                        "{} on {}: {steps} steps go {walked:.0} m along `{walk}`, {length:.0} m long",
                        run.name, tier.name
                    ));
                }
            }
        }
        found.dedup();
        found
    }

    /// The frames a run's bench measures on `tier`.
    pub fn frames(&self, run: &Run, tier: &Tier, smoke: Option<Smoke>) -> u32 {
        let frames = match (run.tier_frames.get(&tier.name), run.frames) {
            (Some(own), _) => *own,
            (None, Frames::Lap) => tier.lap,
            // The sparse zone loop steps exactly once, even when paced. Timed
            // walks advance at the tier rate. Fights have their own loop.
            (None, Frames::Steps(steps)) => {
                if run.args.iter().any(|arg| arg == "--draw-every") {
                    steps
                } else {
                    steps.div_ceil(tier.steps)
                }
            }
            (None, Frames::Count(count)) => count,
        };
        smoke.map_or(frames, |smoke| frames.min(smoke.frames))
    }

    /// Requested frames are a minimum. Count the final, possibly short step
    /// frame of every lap. Delays waiting for a restart are extra wall time.
    fn work_frames(&self, run: &Run, tier: &Tier, smoke: Option<Smoke>) -> u64 {
        let requested = u64::from(self.frames(run, tier, smoke));
        let Some(ticks) = run.replay().and_then(|file| self.replay_ticks.get(file)) else {
            return requested;
        };
        let lap = u64::from(ticks.div_ceil(tier.steps));
        requested.div_ceil(lap) * lap
    }

    /// A unit's stated length: its load, then its phases' frames at the tier's rate, or its pace where that's
    /// slower, in whole seconds.
    fn seconds(&self, run: &Run, tier: &Tier, smoke: Option<Smoke>) -> u32 {
        let length = self.length(run, tier, smoke, tier.frames_a_second, tier.startup_seconds);
        u32::try_from(length).unwrap_or(u32::MAX)
    }

    /// A unit's length at `frames_a_second` after a load of `startup_seconds`, or at its pace where that's slower.
    fn length(
        &self,
        run: &Run,
        tier: &Tier,
        smoke: Option<Smoke>,
        frames_a_second: u32,
        startup_seconds: u32,
    ) -> u64 {
        let frames = self.work_frames(run, tier, smoke) * u64::from(run.phases);
        let rate = run.pace(&tier.name).map_or(frames_a_second, |pace| pace.min(frames_a_second));
        u64::from(startup_seconds) + frames.div_ceil(u64::from(rate.max(1)))
    }

    /// How long a device (a phone, the iOS Simulator or the Android emulator) may take over `unit` before its runner
    /// stops it (M6 B10c): four times the unit's length at a device's planning figures ([`DEVICE_FRAMES_A_SECOND`],
    /// [`DEVICE_STARTUP_SECONDS`]), and 600 s for the bundle's install and the device's first compile. Never this
    /// Mac's figures: a device draws no faster when this Mac does.
    pub fn device_deadline(&self, unit: &Unit, smoke: Option<Smoke>) -> std::time::Duration {
        let (run, tier) = (&self.runs[unit.run], &self.tiers[unit.tier]);
        let length = self.length(run, tier, smoke, DEVICE_FRAMES_A_SECOND, DEVICE_STARTUP_SECONDS);
        std::time::Duration::from_secs(length * 4 + 600)
    }

    /// The timed units packed into sittings, in order: each sitting one tier's and one [`Kind`]'s, none past
    /// [`Self::sitting_seconds`] by its units' stated lengths, and a round's units of a pair in one sitting. Each
    /// tier and kind's first sitting goes ahead of the rest (`calibrates`): those set the load limits (M6 Z3), so
    /// each tier and kind's heaviest run (the longest round by its units' stated lengths, a paced walk's aside) is
    /// packed into it. Each run
    /// an exit test judges or reads ([`Run::opens_sitting`]) opens a sitting of its own, a pair's arms together, so it
    /// starts against the manifest's bound on a quiet machine.
    pub fn sittings(&self, smoke: Option<Smoke>) -> Vec<Sitting> {
        let mut units = self.units(smoke);
        // Each tier and kind's heaviest run, by a round's stated seconds over its arms; never a paced walk, which
        // waits on its pace and lifts the load least, however long it's stated (M6 B10c).
        let mut round_seconds: BTreeMap<(usize, Kind, usize), u32> = BTreeMap::new();
        for unit in units.iter().filter(|unit| unit.round == 1 && !self.runs[unit.run].paced()) {
            *round_seconds.entry((unit.tier, self.runs[unit.run].kind(), unit.run)).or_default() +=
                unit.seconds;
        }
        let mut heaviest: BTreeMap<(usize, Kind), (u32, usize)> = BTreeMap::new();
        for ((tier, kind, run), seconds) in round_seconds {
            let entry = heaviest.entry((tier, kind)).or_insert((seconds, run));
            // The first in the manifest's order among equals.
            if seconds > entry.0 {
                *entry = (seconds, run);
            }
        }
        // Within a round and tier, the runs by kind, each kind's in its order, its heaviest first in round 1.
        units.sort_by_key(|unit| {
            let kind = self.runs[unit.run].kind();
            let first =
                unit.round == 1 && heaviest.get(&(unit.tier, kind)).is_some_and(|(_, run)| *run == unit.run);
            (unit.round, unit.tier, kind, !first)
        });
        let mut sittings: Vec<Sitting> = Vec::new();
        let mut index = 0;
        while index < units.len() {
            // A pair's variants for one round go together, so they alternate inside one hold.
            let unit = &units[index];
            let kind = self.runs[unit.run].kind();
            let group = units[index..]
                .iter()
                .take_while(|next| next.run == unit.run && next.tier == unit.tier && next.round == unit.round)
                .count();
            let block = &units[index..index + group];
            let seconds: u32 = block.iter().map(|unit| unit.seconds).sum();
            // A unit an exit test judges or reads opens a sitting of its own, so it starts against the manifest's
            // bound on a quiet machine; never two in one sitting.
            let fits = !self.runs[unit.run].opens_sitting()
                && sittings.last().is_some_and(|sitting| {
                    sitting.tier == unit.tier
                        && sitting.kind == kind
                        && sitting.seconds() + seconds <= self.sitting_seconds
                });
            if fits {
                sittings.last_mut().expect("a sitting").units.extend_from_slice(block);
            } else if seconds <= self.sitting_seconds {
                sittings.push(Sitting { tier: unit.tier, kind, units: block.to_vec(), calibrates: false });
            } else {
                // A pair too long to share a hold: each variant in a hold of its own, still alternating.
                for unit in block {
                    sittings.push(Sitting {
                        tier: unit.tier,
                        kind,
                        units: vec![unit.clone()],
                        calibrates: false,
                    });
                }
            }
            index += group;
        }
        let mut seen = BTreeSet::new();
        for sitting in &mut sittings {
            sitting.calibrates = seen.insert((sitting.tier, sitting.kind));
        }
        // Stable: the calibrating sittings in their order, then the rest in theirs.
        sittings.sort_by_key(|sitting| !sitting.calibrates);
        sittings
    }

    /// Each unit of the run called `run` for one round, on the tiers its runs on that `cook` draws, each variant
    /// in its order, named for `device` (M6 X3: the phone session's arms, one round on the device it installs).
    pub fn one_round(&self, run: &str, cook: Cook, device: &str, smoke: Option<Smoke>) -> Option<Vec<Unit>> {
        let (run_index, run) = self.runs.iter().enumerate().find(|(_, candidate)| candidate.name == run)?;
        let mut units = Vec::new();
        for (tier_index, tier) in self.tiers.iter().enumerate() {
            if tier.cook != cook || !run.on(&tier.name) {
                continue;
            }
            let variants: Vec<Option<usize>> = if run.variants.is_empty() {
                vec![None]
            } else {
                (0..run.variants.len()).map(Some).collect()
            };
            for variant in variants {
                units.push(Unit {
                    name: unit_name(run, tier, variant, Some(device), 1),
                    run: run_index,
                    tier: tier_index,
                    variant,
                    device: None,
                    round: 1,
                    seconds: self.seconds(run, tier, smoke),
                });
            }
        }
        Some(units)
    }

    /// The sandbox's arguments for `unit`: the tier and size, the frames, the trace if the run takes one and
    /// `trace` names a file (a device's units write none), then the run's, its tier's and its variant's
    /// arguments, with `{replays}` filled in.
    pub fn args(&self, unit: &Unit, smoke: Option<Smoke>, replays: &str, trace: Option<&str>) -> Vec<String> {
        let (run, tier) = (&self.runs[unit.run], &self.tiers[unit.tier]);
        let size = match smoke {
            Some(smoke) => smoke.size,
            None => run.size.as_deref().unwrap_or(&tier.size),
        };
        let frames = self.frames(run, tier, smoke).to_string();
        let mut args: Vec<String> =
            ["--bench", &frames, "--tier", &tier.name, "--size", size].map(str::to_owned).to_vec();
        if let Some(trace) = trace.filter(|_| run.trace) {
            args.extend(["--bench-trace".to_owned(), trace.to_owned()]);
        }
        let extra = run.tier_args.get(&tier.name).into_iter().flatten();
        let variant = unit.variant.map(|index| &run.variants[index].args).into_iter().flatten();
        for arg in run.args.iter().chain(extra).chain(variant) {
            args.push(arg.replace("{replays}", replays));
        }
        args
    }
}

impl Run {
    /// The replay all arms play, if any.
    pub fn replay(&self) -> Option<&str> {
        let pair = self.args.windows(2).find(|pair| pair[0] == "--replay")?;
        pair[1].rsplit('/').next()
    }

    /// Whether it runs on the tier called `tier`.
    pub fn on(&self, tier: &str) -> bool {
        self.tiers.is_empty() || self.tiers.iter().any(|name| name == tier)
    }

    /// Whether its counts must read the same in every round: a run of counts alone (`--draw-every`) that sees
    /// every texture whole. A timed run streams textures as a game does, and a counting run told to stream
    /// does too, so their streaming rows follow when each read lands.
    pub fn exact(&self) -> bool {
        !self.timed && !self.arguments().any(|args| value(args, "--texture-streaming") == Some("on"))
    }

    /// Whether an exit test judges it on this Mac (M6 Z3): it serves one that isn't a package's pair and stands in
    /// for nothing, or holds a line of its own (a probe's exit test 11, 14 or 15).
    pub fn judged(&self) -> bool {
        let serves = !self.serves.is_empty() && !self.serves.contains(&3) && self.stands_in.is_none();
        (serves && self.devices.is_empty()) || !self.lines.is_empty()
    }

    /// Whether it opens a sitting of its own (M6 B10c): an exit test judges it ([`Run::judged`]), or it is one of exit
    /// test 3's ([`EXIT_TEST_3`]), whose fight is judged through the reference and whose cut-in's pair is read
    /// beside it, so both start against the manifest's bound as every judged run does.
    pub fn opens_sitting(&self) -> bool {
        self.judged() || EXIT_TEST_3.contains(&self.name.as_str())
    }

    /// What kind of load it puts on the machine ([`Kind`]): a fight where it or any arm or tier plays one
    /// (`--arena`, `--replay`), else nature where it walks the nature zone (`--zone nature…`), else the rest.
    pub fn kind(&self) -> Kind {
        let fights = |args: &[String]| args.iter().any(|arg| matches!(flag(arg), "--arena" | "--replay"));
        let nature = |args: &[String]| value(args, "--zone").is_some_and(|zone| zone.starts_with("nature"));
        if self.arguments().any(fights) {
            Kind::Fights
        } else if self.arguments().any(nature) {
            Kind::Nature
        } else {
            Kind::Rest
        }
    }

    /// Whether it runs a day along its walk (`--day-length`), whose phases must start at one hour.
    pub fn runs_the_day(&self) -> bool {
        self.arguments().flatten().any(|arg| flag(arg) == "--day-length")
    }

    pub(super) fn day_on(&self, tier: &str, arm: Option<&Variant>) -> bool {
        self.args
            .iter()
            .chain(self.tier_args.get(tier).into_iter().flatten())
            .chain(arm.into_iter().flat_map(|variant| &variant.args))
            .any(|arg| flag(arg) == "--day-length")
    }

    fn arguments(&self) -> impl Iterator<Item = &[String]> {
        std::iter::once(self.args.as_slice())
            .chain(self.tier_args.values().map(Vec::as_slice))
            .chain(self.variants.iter().map(|variant| variant.args.as_slice()))
    }

    /// Its frames a second on the tier called `tier` under `--bench-pace` (M5 Z2): a walk paced at the tier's
    /// frame time, each frame a frame's time as a game's is, so the streamer's waits are read in frames that
    /// last one. `None` unpaced; `Some(0)` for a pace that isn't a count, which the check refuses.
    pub fn pace(&self, tier: &str) -> Option<u32> {
        self.tier_args
            .get(tier)
            .and_then(|args| value(args, PACE_FLAG))
            .or_else(|| value(&self.args, PACE_FLAG))
            .map(|rate| rate.parse().unwrap_or(0))
    }

    /// The arm a pair's others are read against ([`Run::base`]), by its index.
    pub fn base_arm(&self) -> usize {
        let named = |name: &str| self.variants.iter().position(|variant| variant.name == name);
        self.base.as_deref().and_then(named).or_else(|| named("off")).or_else(|| named("base")).unwrap_or(0)
    }

    /// Whether any tier's walk is paced: timed work all the same, planned into sittings, even of counts alone.
    pub fn paced(&self) -> bool {
        self.arguments().flatten().any(|arg| flag(arg) == PACE_FLAG)
    }
}

/// A device's planning figures (M6 B10c), which its runner's deadline is four times: the MacBook's slowest tier's
/// frames a second (Mobile-Low's) and its load, as every device deadline read before the manifests took this Mac's.
/// A device's walk at a quarter of this rate, about 21 frames a second, still ends inside its deadline.
pub const DEVICE_FRAMES_A_SECOND: u32 = 85;
pub const DEVICE_STARTUP_SECONDS: u32 = 12;

/// The runs M6's exit test 3 reads (docs/m6-plan.md §1, M6 B10c): the fight that ships, whose GPU frame is judged
/// through the reference's factor at its tier's line, and its cut-in's pair, the clause "a cut-in casting the
/// ultimate". Neither is [`Run::judged`]: a `serves: [3]` marks a package's pair, a cost no verdict reads (M5's
/// meaning, kept), so the fight that ships serves nothing and the cut-in's pair serves 3 as the packages' do.
pub const EXIT_TEST_3: [&str; 2] = ["fight-ships", "fight-ships-cutin"];

fn flag(arg: &str) -> &str {
    arg.split_once('=').map_or(arg, |(key, _)| key)
}

/// The sandbox takes the last occurrence, inline or separate. An absent value is invalid, not an absent flag.
fn value<'a>(args: &'a [String], key: &str) -> Option<&'a str> {
    let index = args.iter().rposition(|arg| flag(arg) == key)?;
    Some(match args[index].split_once('=') {
        Some((_, inline)) => inline,
        None => args.get(index + 1).map_or("", String::as_str),
    })
}

/// The sandbox's bench paced at a tier's frame rate (M5 Z2).
const PACE_FLAG: &str = "--bench-pace";

/// Arguments the runner gives every unit, so a run can't.
const RUNNER_FLAGS: [&str; 4] = ["--bench", "--tier", "--size", "--bench-trace"];

/// A unit's name: `<run>.<tier>[.<variant>][.<device>].r<round>`.
pub(super) fn unit_name(
    run: &Run,
    tier: &Tier,
    variant: Option<usize>,
    device: Option<&str>,
    round: u32,
) -> String {
    let mut name = format!("{}.{}", run.name, tier.name);
    for part in [variant.map(|index| run.variants[index].name.as_str()), device].into_iter().flatten() {
        name.push('.');
        name.push_str(part);
    }
    format!("{name}.r{round}")
}

/// A package's ID in docs/m6-plan.md: a track's capital, its number, and a lowercase letter for a part (`A5a`).
fn package_ok(id: &str) -> bool {
    let mut chars = id.chars();
    let track = chars.next().is_some_and(|c| c.is_ascii_uppercase());
    let rest = chars.as_str();
    let digits = rest.trim_end_matches(|c: char| c.is_ascii_lowercase());
    track
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
        && rest.len() - digits.len() <= 1
}

/// `<width>x<height>`, both above 0.
fn size(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    (width > 0 && height > 0).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const SMALL: &str = r#"(
        type: "sapphire::testkit::ScaleBench",
        version: 1,
        data: (
            preset: "ci",
            rounds: 2,
            sitting_seconds: 600,
            load_bound: 8.0,
            tiers: [
                (name: "desktop-low", size: "1920x1080", cook: desktop, lap: 7600, frames_a_second: 100,
                 startup_seconds: 10),
                (name: "mobile-low", size: "1280x590", cook: mobile, lap: 3800, frames_a_second: 100,
                 startup_seconds: 10),
            ],
            runs: [
                (name: "tour", about: "the tour", args: ["--zone", "district", "--zone-walk", "tour"],
                 frames: Lap, read: [Cpu, Gpu, Counts]),
                (name: "lods", about: "levels", args: ["--zone", "district", "--zone-walk", "tour"],
                 frames: Count(600), read: [Counts], tiers: ["desktop-low"],
                 variants: [(name: "on", args: ["--lods", "on"]), (name: "off", args: ["--lods", "off"])],
                 rows: ["triangles"], beside: Some("tour")),
                (name: "counted", about: "counts", args: ["--draw-every", "7", "--bench-trace", "x"],
                 frames: Count(200), read: [Pipelines], timed: false),
            ],
        ),
    )"#;

    fn small() -> String {
        // The counting run's `--bench-trace` is the runner's: take it out for the manifest that parses.
        SMALL.replace(r#", "--bench-trace", "x""#, "")
    }

    #[test]
    fn a_unit_keeps_the_runners_settings_across_all_argument_layers() {
        let mut manifest = ScaleBench::parse(&small()).unwrap();
        let tier = "desktop-low";
        manifest.runs[1].tier_args.insert(tier.into(), vec!["--size=800x450".into()]);
        assert!(manifest.check().unwrap_err().contains("--size"));
        let run = &mut manifest.runs[1];
        run.tier_args.insert(tier.into(), vec!["--bench-pace=30".into()]);
        run.args.extend(["--bench-pace".into(), "60".into()]);
        run.variants[0].args.push("--day-length=935".into());
        assert!(run.runs_the_day() && run.day_on(tier, Some(&run.variants[0])));
        assert!(!run.day_on(tier, Some(&run.variants[1])));
        assert_eq!(run.pace(tier), Some(30));
        manifest.check().unwrap();
        for reserved in ["--bench", "--bench-trace=log", "--tier", "--bench-pace=15"] {
            manifest.runs[1].variants[1].args.push(reserved.into());
            assert!(manifest.check().unwrap_err().contains(flag(reserved)));
            manifest.runs[1].variants[1].args.pop();
        }
    }

    #[test]
    fn walks_take_steps_and_load_bounds_are_finite() {
        let mut manifest = ScaleBench::parse(&small()).unwrap();
        manifest.tiers[1].steps = 0;
        assert!(manifest.check().unwrap_err().contains("steps"));
        manifest.tiers[1].steps = 2;
        manifest.check().unwrap();
        manifest.load_limit_ceiling = f32::INFINITY;
        assert!(manifest.check().unwrap_err().contains("finite"));
        manifest.load_bound = f32::INFINITY;
        assert!(manifest.check().unwrap_err().contains("finite"));
    }

    /// A committed manifest of `bench/`, by its file's name.
    fn committed(name: &str) -> ScaleBench {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench").join(name);
        ScaleBench::parse(&std::fs::read_to_string(path).expect("the manifest")).expect("it parses")
    }

    /// Every unit of the batch names rows its subject can't be there without (M6 Z3), so none passes by drawing
    /// nothing; and the lines M6's exit tests state in their own words are the manifest's, which the bench's budgets
    /// would judge otherwise: 11.4 ms on Desktop-High where §3.3 says 12.
    #[test]
    fn the_batch_names_its_rows_and_holds_the_exit_tests_lines() {
        let (batch, probes) = (committed("scale.ron"), committed("probes.ron"));
        let bare: Vec<&str> =
            batch.runs.iter().filter(|run| run.exercised.is_empty()).map(|run| run.name.as_str()).collect();
        assert!(bare.is_empty(), "these name no row they must exercise: {bare:?}");
        let held = |manifest: &ScaleBench, run: &str, test: u32, tier: &str| -> Vec<(String, f64)> {
            let run = manifest.run(run).unwrap_or_else(|| panic!("{run}"));
            let lines = run.lines.iter().filter(|line| line.test == test);
            lines.filter_map(|line| Some((line.row.clone(), line.on(tier)?))).collect()
        };
        let frame = |ms: f64| vec![("gpu frame".to_owned(), ms)];
        for (tier, ms) in
            [("desktop-high", 11.4), ("desktop-low", 14.0), ("mobile-high", 13.0), ("mobile-low", 26.0)]
        {
            assert_eq!(held(&batch, "district-fight", 2, tier), frame(ms));
            for (unit, arms) in [
                ("nature-walk", 1),
                ("nature-rain", 3),
                ("nature-fight", 1),
                ("nature-forest", 1),
                ("nature-coast", 1),
            ] {
                let mut expected = vec![("gpu frame".to_owned(), ms); arms];
                if unit == "nature-forest" {
                    let limit = match tier {
                        "desktop-high" => 0.15,
                        "desktop-low" => 0.2,
                        "mobile-high" => 0.25,
                        _ => 0.4,
                    };
                    expected.push(("field cull".into(), limit));
                } else if unit == "nature-coast" {
                    expected.push(("water twin".into(), 0.05));
                }
                assert_eq!(held(&batch, unit, 11, tier), expected, "{unit}");
                assert_eq!(batch.run(unit).unwrap().proposals, Some(1.5), "{unit}");
            }
        }
        assert_eq!(
            held(&batch, "district-bursts", 12, "mobile-low"),
            [("physical animation".to_owned(), 0.4)]
        );
        let rain = held(&probes, "precipitation", 11, "mobile-high");
        assert!((rain[0].1 - 0.45).abs() < 1e-9, "{rain:?}");
        let storm = held(&probes, "day-storm", 15, "desktop-high");
        assert!((storm[0].1 - 0.825).abs() < 1e-9, "{storm:?}");
        assert!(held(&probes, "day-snowy-night", 15, "desktop-low").is_empty());
    }

    /// Exit test 15 reads the frame the game ships (M6 Y5d, the orchestrator's ruling of 2026-12-22): its lines' arms
    /// pass no `--after-resolve-passes`, so they draw every tier's one render pass after the resolve, each probe's
    /// base arm is the shipping clear one, and each keeps Y5c's pass a family beside them, the same arms but for that
    /// flag, as the breakdown.
    #[test]
    fn exit_test_15_reads_the_shipping_frame_with_the_split_pair_beside_it() {
        let probes = committed("probes.ron");
        let split = ["--after-resolve-passes".to_owned(), "split".to_owned()];
        for (name, weather) in [("day-storm", "storm"), ("day-snowy-night", "snow")] {
            let run = probes.run(name).unwrap();
            assert!(!run.args.iter().any(|arg| arg == "--after-resolve-passes"), "{name}");
            let arm = |arm: &str| &run.variants.iter().find(|variant| variant.name == arm).expect(arm).args;
            let lines: Vec<_> = run.lines.iter().filter(|line| line.test == 15).collect();
            assert!(!lines.is_empty(), "{name}");
            // The report's differences read every arm against the shipping clear arm, the line first.
            assert_eq!(run.variants[run.base_arm()].name, "clear-one", "{name}");
            for line in lines {
                let (arm_name, less) = (line.arm.as_deref().unwrap(), line.less.as_deref().unwrap());
                assert_eq!((arm_name, less), (&*format!("{weather}-one"), "clear-one"), "{name}");
                for (shipped, breakdown) in [(arm_name, weather), (less, "clear")] {
                    assert!(!arm(shipped).contains(&split[0]), "{name}'s {shipped}");
                    assert_eq!(
                        *arm(breakdown),
                        [&arm(shipped)[..], &split[..]].concat(),
                        "{name}'s {breakdown}"
                    );
                }
            }
        }
    }

    /// Exit 14 needs both manifests. Only GPU costs are differences, and the phones
    /// draw in the main pass. The CPU line is absolute on each enabled arm.
    #[test]
    fn the_particles_lines_cover_both_worlds_on_every_tier() {
        let (batch, probes) = (committed("scale.ron"), committed("probes.ron"));
        for (tier, combat, world, cpu) in [
            ("desktop-high", 0.6, 0.2, 0.25),
            ("desktop-low", 0.9, 0.3, 0.3),
            ("mobile-high", 0.7, 0.3, 0.4),
            ("mobile-low", 2.2, 0.8, 0.6),
        ] {
            let mut lines = Vec::new();
            for manifest in [&batch, &probes] {
                for run in &manifest.runs {
                    for line in run.lines.iter().filter(|line| line.test == 14) {
                        if let Some(ms) = line.on(tier) {
                            assert_eq!(run.rounds.unwrap_or(manifest.rounds), 2);
                            lines.push((
                                run.name.as_str(),
                                line.row.as_str(),
                                line.arm.as_deref(),
                                line.less.as_deref(),
                                ms,
                            ));
                        }
                    }
                }
            }
            let phone = tier.starts_with("mobile");
            let gpu = if phone { "gpu main" } else { "gpu effects" };
            let expected = [
                ("fight-effects-heavy", "vfx simulation", None, None, cpu),
                ("nature-storm-effects", "vfx simulation", Some("on"), None, cpu),
                ("nature-storm-effects", gpu, Some("on"), Some("off"), world),
                if phone {
                    ("phone-effects-heavy", gpu, Some("heavy"), Some("none"), combat)
                } else {
                    ("fight-effects-heavy", gpu, None, None, combat)
                },
            ];
            assert_eq!(lines.len(), expected.len(), "{tier}: {lines:?}");
            for line in expected {
                assert!(lines.contains(&line), "{tier}: missing {line:?} from {lines:?}");
            }
        }
    }

    /// A probe without what proves its subject drew is refused (M6 Z3): `seen`, or why no count can say it. About
    /// twenty once pointed the camera where their subject wasn't, and read near nothing whatever it cost.
    #[test]
    fn every_probe_says_what_proves_its_subject_drew() {
        let probes = committed("probes.ron");
        let bare: Vec<&str> = probes
            .runs
            .iter()
            .filter(|run| run.seen.is_empty() && run.unseen.is_none())
            .map(|run| run.name.as_str())
            .collect();
        assert!(bare.is_empty(), "these probes prove nothing drew and don't say why: {bare:?}");
    }

    /// The nature zone's rails by their points on the ground, a little under the length the sandbox walks over it.
    fn rails() -> BTreeMap<String, f64> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bench/nature/nature.ron");
        let text = std::fs::read_to_string(path).expect("the nature zone");
        let code: Vec<&str> = text.lines().map(|line| line.split("//").next().unwrap_or_default()).collect();
        let code = code.concat();
        let walks =
            code.split_once("walks: [").expect("its rails").1.split_once("day: \"").expect("their end").0;
        let mut rails = BTreeMap::new();
        for walk in walks.split("name: \"").skip(1) {
            let (name, rest) = walk.split_once('"').expect("a name");
            let points =
                rest.split_once("points: [").expect("points").1.split_once(']').expect("their end").0;
            let numbers: Vec<f64> =
                points.split(['(', ')', ',', ' ']).filter_map(|number| number.parse().ok()).collect();
            let (points, []) = numbers.as_chunks::<2>() else { panic!("{name}'s points are pairs") };
            let length =
                points.windows(2).map(|leg| (leg[1][0] - leg[0][0]).hypot(leg[1][1] - leg[0][1])).sum();
            rails.insert(name.to_owned(), length);
        }
        // The district's tour on the `budget` preset, which a lap ends on (756 m, 40 steps under a lap's), and the
        // water garden's shelf.
        rails.extend([("tour".to_owned(), 760.0), ("shelf_wade".to_owned(), 13.9)]);
        rails
    }

    /// No walk stands still at its rail's end for the rest of its frames without saying why (M6 Z3). Mobile-Low
    /// steps twice a frame, so a count of frames that fits the other tiers' rail runs out there.
    #[test]
    fn no_walk_outlasts_its_rail() {
        let rails = rails();
        assert!(rails.len() > 15 && (rails["valley"] - 396.4).abs() < 0.5, "{rails:?}");
        for name in ["scale.ron", "probes.ron"] {
            let manifest = committed(name);
            assert!(manifest.tiers.iter().all(|tier| tier.lap * tier.steps == 7_600), "a lap is one tour");
            assert_eq!(manifest.outlasted(&rails), Vec::<String>::new(), "{name}");
        }
        let mut probes = committed("probes.ron");
        probes.runs.retain(|run| run.name == "fog-volumes");
        probes.runs[0].tier_frames.clear();
        let stood = probes.outlasted(&rails);
        assert_eq!(stood, ["fog-volumes on mobile-low: 7600 steps go 760 m along `valley`, 396 m long"]);
        probes.runs[0].stands = Some("it looks at the mist".into());
        assert!(probes.outlasted(&rails).is_empty());
    }

    #[test]
    fn a_device_before_the_host_does_not_choose_the_default_preset() {
        let text = small().replace(
            "preset: \"ci\",",
            r#"devices: [
            (name: "sim", about: "a simulator",
             preset: "ci"),
        ],
        preset: "budget","#,
        );
        let manifest = ScaleBench::parse(&text).unwrap();
        assert_eq!(manifest.preset, "budget");
        assert_eq!(manifest.devices[0].preset, "ci");
    }

    #[test]
    fn replay_estimates_complete_every_lap_even_in_smoke() {
        let mut manifest = committed("scale.ron");
        let mut run = manifest.run("counted-fight").unwrap().clone();
        for ticks in [1_600_u32, 1_601] {
            manifest.replay_ticks.insert(run.replay().unwrap().to_owned(), ticks);
            for tier in &manifest.tiers {
                let lap = ticks.div_ceil(tier.steps);
                for minimum in [1, 200, lap - 1, lap, lap + 1] {
                    run.frames = Frames::Count(minimum);
                    let actual = if minimum <= lap { lap } else { 2 * lap };
                    assert_eq!(manifest.work_frames(&run, tier, None), u64::from(actual));
                    assert_eq!(manifest.work_frames(&run, tier, Some(SMOKE)), u64::from(lap));
                    assert_eq!(
                        manifest.seconds(&run, tier, None),
                        tier.startup_seconds + actual.div_ceil(tier.frames_a_second)
                    );
                }
            }
        }
        let walk = manifest.run("counted").unwrap();
        assert_eq!(manifest.work_frames(walk, &manifest.tiers[3], Some(SMOKE)), 200);
    }

    #[test]
    fn the_planned_walks_cover_their_routes_at_both_step_rates() {
        for name in ["scale.ron", "probes.ron"] {
            let manifest = committed(name);
            for unit in manifest.every_unit(None) {
                let run = &manifest.runs[unit.run];
                let args = manifest.args(&unit, None, "", None);
                let Some(walk) = args.windows(2).find(|pair| pair[0] == "--zone-walk") else {
                    continue;
                };
                let expected = match walk[1].as_str() {
                    "tour" if unit.device.is_some() => crate::counts::FRAMES,
                    "tour" if matches!(run.frames, Frames::Lap | Frames::Steps(_)) => 7_600,
                    "walk" if run.about.contains("first half") => 3_800,
                    "walk" if run.frames == Frames::Lap || run.name == "counted-nature" => 7_600,
                    _ => continue,
                };
                let steps = if args.iter().any(|arg| arg == "--draw-every") {
                    1
                } else {
                    manifest.tiers[unit.tier].steps
                };
                let frames = args[1].parse::<u32>().unwrap();
                assert_eq!(frames * steps, expected, "{}", unit.name);
            }
        }
    }

    /// What `seen`, `unseen` and `share` refuse.
    #[test]
    fn a_seen_a_run_cant_hold_is_refused() {
        let with = |fields: &str| {
            let text =
                small().replace("rows: [\"triangles\"], beside", &format!("rows: [], {fields}, beside"));
            ScaleBench::parse(&text).map(|_| ()).unwrap_err()
        };
        assert!(with("seen: [(row: \"draws\", arm: Some(\"gone\"), least: 1)]").contains("doesn't have"));
        assert!(with("seen: [(row: \"draws\", least: 0)]").contains("above 0"));
        let elsewhere = with("seen: [(row: \"draws\", least: 1, tier_least: {\"mobile-low\": 2})]");
        assert!(elsewhere.contains("on tiers the run is on"), "{elsewhere}");
        assert!(with("unseen: Some(\" \")").contains("says why"));
        let both = with("seen: [(row: \"draws\", least: 1)], unseen: Some(\"none\")");
        assert!(both.contains("says why it has none"), "{both}");
        let counted = with("seen: [(row: \"draws\", least: 1, counted: true)]");
        assert!(counted.contains("names no counting run for desktop-low"), "{counted}");
        let single = small().replace(
            "frames: Lap, read: [Cpu, Gpu, Counts]),",
            "frames: Lap, read: [Cpu, Gpu, Counts], seen: [(row: \"draws\", least: 1, counted: true)]),",
        );
        let single = ScaleBench::parse(&single).map(|_| ()).unwrap_err();
        assert!(single.contains("only a pair reads"), "{single}");
        let timed = with("counted_by: {\"desktop-low\": \"walk\"}");
        assert!(timed.contains("a counting run of one arm"), "{timed}");
        let share = with("share: Some((of: \"the water\", row: 40, part: \"draws\"))");
        assert!(share.contains("against a `whole` row or a `cap`"), "{share}");
    }

    /// A `seen`'s `tiers` (M6 line 52) parse, name only tiers the run is on, each once, leave no tier unjudged, and
    /// hold its `tier_least` to the tiers it judges.
    #[test]
    fn a_seens_tiers_are_the_runs_and_judge_only_those() {
        // `tour` runs on both tiers, `lods` on Desktop-Low alone.
        let tour = |fields: &str| {
            small().replace(
                "frames: Lap, read: [Cpu, Gpu, Counts]),",
                &format!("frames: Lap, read: [Cpu, Gpu, Counts], {fields}),"),
            )
        };
        let both = tour(
            "seen: [(row: \"draws\", least: 2, tiers: [\"desktop-low\"]), \
             (row: \"marks\", least: 1, tier_least: {\"mobile-low\": 3}, tiers: [\"mobile-low\"], at: Worst)]",
        );
        let manifest = ScaleBench::parse(&both).expect("parses");
        let seen = &manifest.run("tour").unwrap().seen;
        assert_eq!(seen[0].tiers, ["desktop-low"]);
        assert!(seen[0].judges("desktop-low") && !seen[0].judges("mobile-low"));
        assert!(seen[1].judges("mobile-low") && !seen[1].judges("desktop-low"));
        assert_eq!((seen[1].least_on("mobile-low"), seen[1].at), (3, SeenAt::Worst));
        let anywhere = ScaleBench::parse(&small()).unwrap();
        let plain = Seen {
            row: "draws".into(),
            arm: None,
            least: 1,
            tier_least: BTreeMap::new(),
            tiers: Vec::new(),
            at: SeenAt::P50,
            timing: None,
            counted: false,
        };
        assert!(anywhere.tiers.iter().all(|tier| plain.judges(&tier.name)), "none named judges every tier");

        let refused = |text: String| ScaleBench::parse(&text).map(|_| ()).unwrap_err();
        let lacks = refused(small().replace(
            "rows: [\"triangles\"], beside",
            "rows: [], seen: [(row: \"draws\", least: 1, tiers: [\"mobile-low\"])], beside",
        ));
        assert!(
            lacks.contains("judges \"mobile-low\": each of its `tiers` once, a tier the run is on"),
            "{lacks}"
        );
        let unknown =
            refused(tour("seen: [(row: \"draws\", least: 1, tiers: [\"desktop-low\", \"mobile-lo\"])]"));
        assert!(unknown.contains("judges \"mobile-lo\""), "{unknown}");
        let twice =
            refused(tour("seen: [(row: \"draws\", least: 1, tiers: [\"desktop-low\", \"desktop-low\"])]"));
        assert!(twice.contains("each of its `tiers` once"), "{twice}");
        let unjudged = refused(tour("seen: [(row: \"draws\", least: 1, tiers: [\"desktop-low\"])]"));
        assert!(unjudged.contains("no `seen` judges mobile-low, which it runs on"), "{unjudged}");
        let least_elsewhere = refused(tour(
            "seen: [(row: \"draws\", least: 1, tier_least: {\"mobile-low\": 2}, tiers: [\"desktop-low\"]), \
             (row: \"marks\", least: 1, tiers: [\"mobile-low\"])]",
        ));
        assert!(least_elsewhere.contains("on tiers the run is on and it judges"), "{least_elsewhere}");
        let least_unknown =
            refused(tour("seen: [(row: \"draws\", least: 1, tier_least: {\"mobile-lo\": 2})]"));
        assert!(least_unknown.contains("on tiers the run is on"), "{least_unknown}");
    }

    #[test]
    fn the_manifest_parses_and_refuses_an_unknown_field() {
        let manifest = ScaleBench::parse(&small()).expect("parses");
        assert_eq!(manifest.runs.len(), 3);
        assert_eq!(manifest.tier("mobile-low").map(|tier| tier.lap), Some(3800));
        let unknown = small().replace("rounds: 2,", "rounds: 2, laps: 3,");
        assert!(ScaleBench::parse(&unknown).unwrap_err().contains("laps"), "a field it doesn't know");
        let in_a_run = small().replace("frames: Lap,", "frames: Lap, colour: 3,");
        assert!(ScaleBench::parse(&in_a_run).is_err(), "nor in a run");
    }

    #[test]
    fn the_manifest_refuses_what_the_runner_owns_and_names_that_dont_resolve() {
        assert!(ScaleBench::parse(SMALL).unwrap_err().contains("--bench-trace"));
        let tier = small().replace(r#"tiers: ["desktop-low"]"#, r#"tiers: ["desktop-medium"]"#);
        assert!(ScaleBench::parse(&tier).unwrap_err().contains("desktop-medium"));
        let beside = small().replace(r#"beside: Some("tour")"#, r#"beside: Some("walk")"#);
        assert!(ScaleBench::parse(&beside).unwrap_err().contains("walk"));
        let lone = small().replace(r#", (name: "off", args: ["--lods", "off"])"#, "");
        assert!(ScaleBench::parse(&lone).unwrap_err().contains("two variants"));
        let long = small().replace("frames: Count(600)", "frames: Count(60000)");
        assert!(
            ScaleBench::parse(&long).unwrap_err().contains("past a sitting"),
            "a unit longer than a hold"
        );
    }

    #[test]
    fn a_pairs_rounds_alternate_and_each_round_stays_in_one_sitting() {
        let manifest = ScaleBench::parse(&small()).unwrap();
        let names: Vec<String> = manifest.units(None).into_iter().map(|unit| unit.name).collect();
        assert_eq!(
            names,
            [
                "tour.desktop-low.r1",
                "lods.desktop-low.on.r1",
                "lods.desktop-low.off.r1",
                "tour.mobile-low.r1",
                "tour.desktop-low.r2",
                "lods.desktop-low.off.r2",
                "lods.desktop-low.on.r2",
                "tour.mobile-low.r2",
            ]
        );
        for sitting in manifest.sittings(None) {
            let on = sitting.units.iter().position(|unit| unit.name.contains(".on."));
            let off = sitting.units.iter().position(|unit| unit.name.contains(".off."));
            assert_eq!(on.is_some(), off.is_some(), "a round's pair is held together: {sitting:?}");
        }
        assert_eq!(manifest.counting(None).len(), 4, "counts alone run apart, two rounds a tier");
    }

    #[test]
    fn no_sitting_plans_past_its_length() {
        let manifest = ScaleBench::parse(&small()).unwrap();
        // tour: 10 + 3 × 7600 / 100 = 238 s; lods: 10 + 3 × 600 / 100 = 28 s each.
        let sittings = manifest.sittings(None);
        assert!(sittings.iter().all(|sitting| sitting.seconds() <= 600), "{sittings:?}");
        assert!(sittings.iter().all(|sitting| sitting.units.iter().all(|unit| unit.tier == sitting.tier)));
        assert_eq!(sittings.iter().map(Sitting::seconds).sum::<u32>(), 2 * (238 + 28 + 28 + 124));
        let tight =
            ScaleBench::parse(&small().replace("sitting_seconds: 600", "sitting_seconds: 260")).unwrap();
        let sittings = tight.sittings(None);
        assert!(sittings.iter().all(|sitting| sitting.seconds() <= 260), "{sittings:?}");
        assert!(sittings.len() > 4);
    }

    #[test]
    fn a_units_arguments_put_the_runners_first_and_fill_the_folders() {
        let traced = small().replace(r#"rows: ["triangles"]"#, r#"rows: ["triangles"], trace: true"#);
        let manifest =
            ScaleBench::parse(&traced.replace(r#""--lods", "on""#, r#""--lods", "on", "{replays}/a""#))
                .unwrap();
        let unit =
            manifest.units(None).into_iter().find(|unit| unit.name == "lods.desktop-low.on.r1").unwrap();
        let args = manifest.args(&unit, None, "/r", Some("/t.csv"));
        assert_eq!(
            args[..8],
            ["--bench", "600", "--tier", "desktop-low", "--size", "1920x1080", "--bench-trace", "/t.csv"]
        );
        assert!(args.ends_with(&["--lods".to_owned(), "on".to_owned(), "/r/a".to_owned()]));
        let smoke = manifest.args(&unit, Some(SMOKE), "/r", Some("/t.csv"));
        assert_eq!(smoke[..6], ["--bench", "200", "--tier", "desktop-low", "--size", "320x180"]);
    }

    #[test]
    fn a_variant_mounts_the_cook_beside_the_tiers_it_names() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let pair = manifest.run("cell-levels").expect("D6's pair (M5 Z2)");
        let tier = std::path::Path::new("batch/content/budget/mobile");
        let dirs: Vec<_> = pair.variants.iter().map(|variant| variant.content_dir(tier)).collect();
        assert_eq!(
            dirs,
            [tier.to_owned(), std::path::PathBuf::from("batch/content/budget/mobile-no-cell-levels")]
        );
        let bad = SMALL.replacen("args: [\"--lods\", \"off\"]", "args: [], content: Some(\"No Levels\")", 1);
        assert_ne!(bad, SMALL, "the small manifest has a pair to break");
        assert!(ScaleBench::parse(&bad).is_err(), "a content's name is a run's");
    }

    #[test]
    fn the_committed_manifest_parses_and_plans_every_tier() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let sittings = manifest.sittings(None);
        for tier in 0..manifest.tiers.len() {
            assert!(
                sittings.iter().any(|sitting| sitting.tier == tier),
                "no sitting for {}",
                manifest.tiers[tier].name
            );
        }
        assert!(sittings.iter().all(|sitting| sitting.seconds() <= manifest.sitting_seconds));
        // B4's eight walks, each beside itself.
        let baseline =
            manifest.runs.iter().filter(|run| run.beside.as_deref() == Some(run.name.as_str())).count();
        assert_eq!(baseline * manifest.tiers.len(), 8);
        assert!(!manifest.counting(None).is_empty());
        // The district has had a probe grid and reflection probes since M6 B4: every run in it but B4's day runs and
        // B5's fight that ships pins both off, so it measures the frame M5 measured (B7's arms compare against M5's
        // district fight).
        const DAY: [&str; 9] = [
            "tour-day",
            "tour-day-probes",
            "district-fight-day",
            "district-fight-day-probes",
            "counted-day",
            "fight-ships",
            "fight-ships-cutin",
            "counted-ships",
            "fight-effects-heavy",
        ];
        let mut district = 0;
        for run in &manifest.runs {
            let zone = run.args.windows(2).any(|pair| pair[0] == "--zone" && pair[1].starts_with("district"));
            let fight = run.args.iter().any(|arg| {
                arg.ends_with("/district-encounter.sreplay") || arg.ends_with("/district-ultimate.sreplay")
            });
            if !(zone || fight) || DAY.contains(&run.name.as_str()) {
                continue;
            }
            let pinned = |flag: &str| run.args.iter().any(|arg| arg == flag);
            assert!(
                pinned("--no-probe-grid") && pinned("--no-reflection-probes"),
                "{} pins the probes off",
                run.name
            );
            district += 1;
        }
        assert_eq!(district, 21, "M5, B7 and the defeat bursts in the district");
    }

    /// A phone draws its tier's capped scene onto a native panel and upscales it (spec §3.1's "~1600×740 →
    /// native"), so every phone unit is at a panel's size, never the scene's; and exit test 2's runs give every
    /// tier a pool of exactly half what its cook's district holds whole, in whole MiB rounded down (M5 Z2): the
    /// `texture pool bytes` `counted` holds at the tour's end on B7's district, as bench/scale.ron says.
    #[test]
    fn the_phones_draw_at_a_panel_and_every_tier_streams_under_half_its_cook() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        for tier in manifest.tiers.iter().filter(|tier| tier.cook == Cook::Mobile) {
            assert_eq!(tier.size, "2532x1170", "{} draws at its scene's size", tier.name);
        }
        let whole = |cook: Cook| match cook {
            Cook::Desktop => 2_733_906_860_u64,
            Cook::Mobile => 699_285_048,
        };
        for run in
            manifest.runs.iter().filter(|run| run.name == "streaming" || run.name == "counted-streaming")
        {
            for tier in &manifest.tiers {
                let pool = run.tier_args.get(&tier.name).and_then(|args| {
                    let at = args.iter().position(|arg| arg == "--texture-pool")?;
                    args.get(at + 1)?.parse::<u64>().ok()
                });
                assert_eq!(
                    pool,
                    Some(whole(tier.cook) / 2 / (1 << 20)),
                    "{} on {}: half its cook's whole",
                    run.name,
                    tier.name
                );
                // The desktops' pool holds the views' worst ask on the desktop cook (Desktop-High's, B7's district).
                if tier.cook == Cook::Desktop {
                    assert!(pool.is_some_and(|pool| pool << 20 >= 1_263_504_874), "{}", tier.name);
                }
            }
        }
    }

    /// The counting walk under a binding pool is paced at each tier's frame rate (tiers.ron's `frame_rate`), so
    /// it's timed work, planned into the sittings and never run beside them, lasting its frames at that rate.
    #[test]
    fn the_streaming_counting_walk_is_paced_and_planned_into_the_sittings() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let run = manifest.run("counted-streaming").unwrap();
        let paces: Vec<_> = manifest.tiers.iter().map(|tier| run.pace(&tier.name)).collect();
        assert_eq!(paces, [Some(60), Some(60), Some(60), Some(30)]);
        assert!(run.paced() && !run.timed, "read as counts");
        let named =
            |units: Vec<Unit>| units.into_iter().any(|unit| unit.name.starts_with("counted-streaming."));
        assert!(named(manifest.units(None)) && !named(manifest.counting(None)));
        let unit =
            manifest.units(None).into_iter().find(|unit| unit.name == "counted-streaming.mobile-low.r1");
        let tier = &manifest.tiers[3];
        assert_eq!(unit.unwrap().seconds, tier.startup_seconds + 7_600_u32.div_ceil(30));
        assert!(manifest.run("counted").unwrap().pace("desktop-high").is_none());
        let mut mixed = ScaleBench::parse(&small()).unwrap();
        mixed.runs[2].tier_args.insert("mobile-low".into(), vec!["--bench-pace=30".into()]);
        assert!(mixed.units(None).iter().filter(|unit| unit.run == 2).all(|unit| unit.tier == 1));
        assert!(mixed.counting(None).iter().any(|unit| unit.run == 2 && unit.tier == 0));
        let unpaced = include_str!("../../../../bench/scale.ron")
            .replace("\"--bench-pace\", \"30\"", "\"--bench-pace\"");
        assert!(ScaleBench::parse(&unpaced).unwrap_err().contains("--bench-pace on mobile-low"));
    }

    /// A run on a device (M5 Z2) is apart from the batch: none of its units is the Mac's, each device has its
    /// own, named for it, and a device's run must be of counts alone on a device the manifest lists.
    #[test]
    fn a_devices_units_are_its_own_and_its_run_counts_alone() {
        let with_devices = small().replace(
            "            ],\n        ),\n    )",
            r#"                (name: "device", about: "on a device", args: ["--draw-every", "7"], frames: Lap,
                 tiers: ["mobile-low"], rounds: Some(1), read: [Counts], timed: false, devices: ["sim", "emu"]),
            ],
            devices: [
                (name: "sim", about: "a simulator", preset: "ci"),
                (name: "emu", about: "an emulator", preset: "ci"),
            ],
        ),
    )"#,
        );
        assert_ne!(with_devices, small(), "the small manifest has a device's run");
        let manifest = ScaleBench::parse(&with_devices).expect("parses");
        assert!(
            manifest.units(None).iter().chain(&manifest.counting(None)).all(|unit| unit.device.is_none())
        );
        assert!(!manifest.counting(None).iter().any(|unit| unit.name.starts_with("device.")));
        let emu = manifest.device("emu").expect("a device");
        let names: Vec<String> =
            manifest.on_device(emu, &[], None).into_iter().map(|unit| unit.name).collect();
        assert_eq!(names, ["device.mobile-low.emu.r1"]);
        assert!(manifest.on_device(emu, &["desktop-low".to_owned()], None).is_empty());
        assert_eq!(
            manifest.every_unit(None).len(),
            manifest.units(None).len() + manifest.counting(None).len() + 2
        );
        let unknown = with_devices.replace("\"sim\", \"emu\"]", "\"sim\", \"phone\"]");
        assert!(ScaleBench::parse(&unknown).unwrap_err().contains("phone"));
        let timed = with_devices.replace("read: [Counts], timed: false, devices", "read: [Counts], devices");
        assert!(ScaleBench::parse(&timed).unwrap_err().contains("counts alone"));
    }

    /// The devices' walk is `counted-streaming`'s, paced as it is, under the `ci` district's pool on the phone
    /// tiers alone: 27 MiB, the smallest whole MiB that holds the views' worst ask (28,029,525 bytes since M6
    /// A21's eye atlas, tests/counts/district-ci.txt's `streamed texture bytes` on the phones) and the 28,057,912
    /// its phone tree holds whole (`texture pool bytes`), the orchestrator's ruling (M5 Z2; 28 MiB before M6 K4's
    /// control fold).
    #[test]
    fn the_devices_walk_counted_streamings_walk_under_half_the_ci_districts_textures() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let (device, counted) =
            (manifest.run("device-streaming").unwrap(), manifest.run("counted-streaming").unwrap());
        assert_eq!(device.args, counted.args);
        assert_eq!(device.devices, ["ios-sim", "android"]);
        assert!(manifest.devices.iter().all(|device| device.preset == "ci"));
        let table = include_str!("../../../../tests/counts/district-ci.txt");
        let worst = |tier: &str, row: &str| -> u64 {
            table
                .lines()
                .find(|line| line.starts_with(&format!("{tier}-dusk | {row} |")))
                .and_then(|line| line.split(" worst ").nth(1)?.split_whitespace().next()?.parse().ok())
                .unwrap_or_else(|| panic!("{tier}: the ci walk's {row}"))
        };
        for tier in ["mobile-high", "mobile-low"] {
            let (ask, whole) = (worst(tier, "streamed texture bytes"), worst(tier, "texture pool bytes"));
            let pool: u64 = device.tier_args[tier][1].parse().unwrap();
            assert_eq!(device.tier_args[tier][0], "--texture-pool");
            assert_eq!(pool, 27, "{tier}: the device rows' pool");
            assert!(pool << 20 >= ask, "{tier}: it holds the views' worst ask");
            assert_eq!(whole >> 20, pool - 1, "{tier}: within a MiB of the whole");
            assert_eq!(device.pace(tier), counted.pace(tier), "{tier}: paced as the batch's walk");
        }
        assert!(
            device.tiers.iter().all(|tier| manifest.tier(tier).is_some_and(|tier| tier.cook == Cook::Mobile))
        );
    }

    /// The devices' cold boot (M6 Z1) is W1b's every-feature walk, a frame in seven drawn, and comes first on each
    /// device and tier: a walk before it would fill the pipeline cache it boots from empty.
    #[test]
    fn the_devices_boot_cold_into_the_every_feature_walk() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let (boot, walk) = (manifest.run("device-nature").unwrap(), manifest.run("nature-all").unwrap());
        assert_eq!(boot.args[..2], ["--draw-every", "7"]);
        assert_eq!((&boot.args[2..], boot.frames), (&walk.args[..], walk.frames));
        for device in 0..manifest.devices.len() {
            for tier in ["mobile-high", "mobile-low"] {
                let units = manifest.on_device(device, &[tier.to_owned()], None);
                assert!(units[0].name.starts_with("device-nature."), "{tier}: {}", units[0].name);
            }
        }
    }

    /// M6 B7's two runs are the batch's district fight, by its own arguments: on the phones alone with the compute
    /// pool at one thread, three and the machine's own (`fight-pool`, M6's probes since B9), and on every tier
    /// waiting for every frame and overlapped (the batch's `fight-overlap`).
    #[test]
    fn the_pool_and_overlap_arms_are_the_district_fights() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let fight = manifest.run("district-fight").unwrap();
        let arms = |run: &Run| -> Vec<(String, Vec<String>)> {
            run.variants.iter().map(|variant| (variant.name.clone(), variant.args.clone())).collect()
        };
        let owned = |args: &[&str]| -> Vec<String> { args.iter().map(|arg| (*arg).to_owned()).collect() };
        assert!(manifest.run("fight-pool").is_none(), "moved to the probes");
        let bursts = manifest.run("district-bursts").unwrap();
        let mut expected = fight.args.clone();
        expected.extend(owned(&["--defeat-burst", "420,900"]));
        assert_eq!((&bursts.args, bursts.frames), (&expected, fight.frames));
        assert!(fight.lines.iter().all(|line| line.test != 12));
        let pool = probes.run("fight-pool").unwrap();
        assert_eq!((&pool.args, pool.frames, pool.trace), (&fight.args, fight.frames, true));
        assert_eq!(pool.tiers, ["mobile-high", "mobile-low"]);
        assert!(
            pool.tiers.iter().all(|tier| probes.tier(tier).is_some_and(|tier| tier.cook == Cook::Mobile))
        );
        assert_eq!(
            arms(pool),
            [
                ("one".to_owned(), owned(&["--compute-threads", "1"])),
                ("three".to_owned(), owned(&["--compute-threads", "3"])),
                ("mac".to_owned(), Vec::new()),
            ]
        );
        let overlap = manifest.run("fight-overlap").unwrap();
        assert_eq!((&overlap.args, overlap.frames), (&fight.args, fight.frames));
        assert!(overlap.tiers.is_empty(), "every tier");
        assert_eq!(
            arms(overlap),
            [("waits".to_owned(), Vec::new()), ("overlaps".to_owned(), owned(&["--bench-overlap"]))]
        );
        let count =
            |units: Vec<Unit>, name: &str| units.iter().filter(|unit| unit.name.starts_with(name)).count();
        assert_eq!(count(probes.units(None), "fight-pool."), 3 * 2 * 2);
        assert_eq!(count(manifest.units(None), "fight-overlap."), 2 * 4 * 2);
    }

    /// M6's probes (`bench/probes.ron`, M6 B9).
    const PROBES: &str = include_str!("../../../../bench/probes.ron");

    /// docs/m6-plan.md, whose rows say which packages wait on B9.
    const PLAN: &str = include_str!("../../../../docs/m6-plan.md");

    /// The packages whose plan row names B9 among what it waits on but that no run here settles, each with why:
    /// what it reads is its own, or another package's.
    const LEFT_OUT: [(&str, &str); 2] =
        [("Z1", "the exit run"), ("N14", "its own probe, added in its pull request")];

    /// Each package row of the plan (`| ID | ... | size | waits on | as built |`): its ID and what it waits on.
    fn plan_rows() -> Vec<(&'static str, &'static str)> {
        PLAN.lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.strip_prefix("| ")?.split(" | ").collect();
                let id = cells.first()?.trim();
                (cells.len() >= 4 && package_ok(id)).then(|| (id, cells[cells.len() - 2]))
            })
            .collect()
    }

    /// The probes parse and plan on the batch's tiers, from its preset, each sitting within its length and every
    /// tier with one; they serve no exit test, and none of their runs has a batch's run's name, so neither's logs
    /// can be read for the other's.
    #[test]
    fn the_probes_plan_on_the_batchs_tiers_apart_from_its_runs() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        assert_eq!(probes.title(), "M6's probes");
        assert_eq!(probes.preset, batch.preset, "they run from the batch's prepared content");
        let tiers = |manifest: &ScaleBench| -> Vec<(String, String, Cook, u32)> {
            let tiers = manifest.tiers.iter();
            tiers.map(|tier| (tier.name.clone(), tier.size.clone(), tier.cook, tier.lap)).collect()
        };
        assert_eq!(tiers(&probes), tiers(&batch));
        let sittings = probes.sittings(None);
        for tier in 0..probes.tiers.len() {
            assert!(sittings.iter().any(|sitting| sitting.tier == tier), "{}", probes.tiers[tier].name);
        }
        assert!(sittings.iter().all(|sitting| sitting.seconds() <= probes.sitting_seconds));
        // A round's arms share a sitting, so they alternate inside one hold.
        for unit in probes.units(None) {
            let held = sittings.iter().find(|sitting| sitting.units.contains(&unit)).unwrap();
            let arms = probes
                .units(None)
                .into_iter()
                .filter(|other| (other.run, other.tier, other.round) == (unit.run, unit.tier, unit.round));
            assert!(arms.into_iter().all(|arm| held.units.contains(&arm)), "{}", unit.name);
        }
        assert!(probes.runs.iter().all(|run| run.serves.is_empty() && run.devices.is_empty()));
        assert!(probes.runs.iter().all(|run| batch.run(&run.name).is_none()), "a name of the batch's");
        assert!(!probes.counting(None).is_empty(), "the character pixels' counted run");
    }

    /// Every package whose plan row waits on B9 is settled by a run of the probes or of the batch, or is left out
    /// with its reason; nothing left out is also settled or has stopped waiting on B9; and every package a run
    /// settles is a row of the plan.
    #[test]
    fn every_package_b9_names_is_settled_by_a_run() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let mut settled: BTreeSet<&str> = probes.packages().into_keys().collect();
        settled.extend(batch.packages().into_keys());
        let rows = plan_rows();
        assert!(rows.len() > 200, "the plan's package rows: {}", rows.len());
        let waits: BTreeSet<&str> = rows
            .iter()
            .filter(|(_, waits_on)| waits_on.split(|c: char| !c.is_ascii_alphanumeric()).any(|id| id == "B9"))
            .map(|(id, _)| *id)
            .collect();
        let left_out: BTreeSet<&str> = LEFT_OUT.iter().map(|(id, _)| *id).collect();
        let unsettled: Vec<&&str> =
            waits.iter().filter(|id| !settled.contains(**id) && !left_out.contains(**id)).collect();
        assert!(unsettled.is_empty(), "wait on B9 with no run and no reason: {unsettled:?}");
        assert!(left_out.iter().all(|id| waits.contains(id) && !settled.contains(id)), "{left_out:?}");
        let ids: BTreeSet<&str> = rows.iter().map(|(id, _)| *id).collect();
        assert!(settled.iter().all(|id| ids.contains(id)), "a package the plan doesn't have: {settled:?}");
        assert!(settled.is_superset(&["S1", "P1", "J1", "J3", "F5", "E2", "B7"].into()));
        assert!(ScaleBench::parse(&PROBES.replacen("settles: [\"P1\"", "settles: [\"p1\"", 1)).is_err());
    }

    /// M6 F6's probe is B5's fight that ships by its exact arguments, whose cues draw effects after the resolve, on
    /// the two tiers with temporal AA, the shipping frame against the frame before F6.
    #[test]
    fn the_resolve_outputs_probe_is_the_fight_that_ships() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, ships) = (probes.run("resolve-outputs").unwrap(), batch.run("fight-ships").unwrap());
        assert_eq!((&probe.args, probe.frames), (&ships.args, ships.frames));
        assert_eq!(probe.tiers, ["desktop-high", "desktop-low"]);
        let arms: Vec<(&str, &[String])> =
            probe.variants.iter().map(|variant| (variant.name.as_str(), variant.args.as_slice())).collect();
        let separate = ["--resolve-outputs".to_owned(), "separate".to_owned()];
        assert_eq!(arms, [("inline", &[][..]), ("separate", &separate[..])]);
    }

    /// M6 S3's probes are `df-terms`' district fight on every tier and `pk-terms`' party fight on the desktops, by
    /// their exact arguments and frames, the shipping receiver against no receiving, one tap and classified.
    #[test]
    fn the_shadow_receiving_probes_are_the_terms_fights() {
        let probes = ScaleBench::parse(PROBES).unwrap();
        let owned = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        for (name, terms, tiers) in [
            ("shadow-receiving", "df-terms", &[][..]),
            ("shadow-receiving-party", "pk-terms", &["desktop-high", "desktop-low"][..]),
        ] {
            let (probe, terms) = (probes.run(name).unwrap(), probes.run(terms).unwrap());
            assert_eq!((&probe.args, probe.frames), (&terms.args, terms.frames), "{name}");
            assert_eq!(probe.tiers, tiers, "{name}");
            let arms: Vec<(String, Vec<String>)> =
                probe.variants.iter().map(|variant| (variant.name.clone(), variant.args.clone())).collect();
            let expected = [
                ("base", owned(&[])),
                ("no-receiving", owned(&["--measure-no-shadow-receiving"])),
                ("one-tap", owned(&["--measure-one-shadow-tap"])),
                ("classified", owned(&["--shadow-classify", "on"])),
            ]
            .map(|(arm, args)| (arm.to_owned(), args));
            assert_eq!(arms, expected, "{name}");
            assert_eq!(probe.rows, ["gpu frame", "gpu main", "gpu shadows", "cascades drawn"], "{name}");
        }
    }

    /// M6 N4b's probe is B5's fight that ships by its exact arguments and frames on Desktop-Low and Mobile-Low, the
    /// painted sheets (`--effect-sheets on`) against the fight as it ships.
    #[test]
    fn the_effect_sheets_probe_is_the_fight_that_ships() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, ships) = (probes.run("effect-sheets").unwrap(), batch.run("fight-ships").unwrap());
        assert_eq!((&probe.args, probe.frames), (&ships.args, ships.frames));
        assert_eq!(probe.tiers, ["desktop-low", "mobile-low"]);
        let arms: Vec<(&str, &[String])> =
            probe.variants.iter().map(|variant| (variant.name.as_str(), variant.args.as_slice())).collect();
        let on = ["--effect-sheets".to_owned(), "on".to_owned()];
        assert_eq!(arms, [("on", &on[..]), ("off", &[][..])]);
    }

    /// M6 J6b's probes are B5's fight that ships and B4's tour at midday by their exact arguments and frames, on
    /// every tier, the patched draw list against the list rebuilt for every change.
    #[test]
    fn the_kept_draw_list_probes_are_the_fight_that_ships_and_the_tour_at_midday() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        for (name, unit) in [("kept-draw-list-fight", "fight-ships"), ("kept-draw-list-tour", "tour-day")] {
            let (probe, walked) = (probes.run(name).unwrap(), batch.run(unit).unwrap());
            assert_eq!((&probe.args, probe.frames), (&walked.args, walked.frames), "{name}");
            assert!(probe.tiers.is_empty(), "{name}: every tier");
            let arms: Vec<(&str, &[String])> = probe
                .variants
                .iter()
                .map(|variant| (variant.name.as_str(), variant.args.as_slice()))
                .collect();
            let arm = |name: &str| ["--draw-list".to_owned(), name.to_owned()];
            assert_eq!(arms, [("patch", &arm("patch")[..]), ("rebuild", &arm("rebuild")[..])], "{name}");
            assert_eq!(probe.settles, ["J6b"], "{name}");
        }
    }

    /// M6 E4's probe is B4's `district-fight-day-probes` `both` arm by its exact arguments and frames on the two
    /// desktops, with the set shown again every 30 frames so the timed phase holds show frames, composed whole
    /// against spread over frames.
    #[test]
    fn the_probe_show_probe_is_the_district_day_fight_shown_again() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, day) =
            (probes.run("e4-probe-show").unwrap(), batch.run("district-fight-day-probes").unwrap());
        let both = day.variants.iter().find(|variant| variant.name == "both").unwrap();
        assert!(both.args.is_empty(), "the `both` arm is the run's arguments alone");
        let reshow = ["--reflection-reshow".to_owned(), "30".to_owned()];
        assert_eq!(probe.args, [&day.args[..], &reshow[..]].concat());
        assert_eq!((probe.frames, &probe.tiers), (day.frames, &day.tiers));
        assert!(probe.trace, "the show frames are read from the trace");
        let arms: Vec<(&str, &[String])> =
            probe.variants.iter().map(|variant| (variant.name.as_str(), variant.args.as_slice())).collect();
        let (all, spread) =
            (["--probe-show".to_owned(), "all".to_owned()], ["--probe-show".to_owned(), "spread".to_owned()]);
        assert_eq!(arms, [("all", &all[..]), ("spread", &spread[..])]);
        assert_eq!(probe.settles, ["E4"]);
    }

    /// M6 N5's probe is B5's fight that ships by its exact arguments and frames on every tier (its kill line is any
    /// tier's), the look's terms over the painted sheets (`--effect-terms on`) against the sheets alone.
    #[test]
    fn the_effect_terms_probe_is_the_fight_that_ships() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, ships) = (probes.run("effect-terms").unwrap(), batch.run("fight-ships").unwrap());
        assert_eq!((&probe.args, probe.frames), (&ships.args, ships.frames));
        assert_eq!(probe.tiers, ["desktop-high", "desktop-low", "mobile-high", "mobile-low"]);
        let arms: Vec<(&str, Vec<&str>)> = probe
            .variants
            .iter()
            .map(|variant| (variant.name.as_str(), variant.args.iter().map(String::as_str).collect()))
            .collect();
        let sheets = vec!["--effect-sheets", "on"];
        let terms = vec!["--effect-sheets", "on", "--effect-terms", "on"];
        assert_eq!(arms, [("terms", terms), ("sheets", sheets)]);
    }

    /// M6 N8b's probe is the batch's `nature-storm-effects` by its exact arguments and frames with the world's own
    /// effects on (that unit's `on` arm), on every tier, the motes' arm against the walk as it ships.
    #[test]
    fn the_stateless_probe_is_the_storm_walk_with_its_effects() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, storm) = (probes.run("stateless").unwrap(), batch.run("nature-storm-effects").unwrap());
        let mut args = storm.args.clone();
        args.extend(["--world-effects".to_owned(), "on".to_owned()]);
        assert_eq!((&probe.args, probe.frames), (&args, storm.frames));
        assert_eq!(probe.tiers, ["desktop-high", "desktop-low", "mobile-high", "mobile-low"]);
        let arms: Vec<(&str, Vec<&str>)> = probe
            .variants
            .iter()
            .map(|variant| (variant.name.as_str(), variant.args.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(arms, [("on", vec!["--stateless", "on"]), ("off", vec!["--stateless", "off"])]);
    }

    /// M6 V8a's and V8b's probe saw its subject only if the `on` arm's press wrote texels and the main view held
    /// trenches, each at its median, on both its tiers: a walk whose bodies never reached the snow, or whose
    /// trenches stood out of view, reads the trail's pass and the snow's draw at near nothing whatever they cost.
    /// From M6 V8d to its kill line (line 78) the press refilled only its rectangle, its texels on the walk a body's
    /// trail (p50 10,150 on Mobile-High, 38,170 on Desktop-High), so its least is 8,000 on Mobile-High and 32,000 on
    /// Desktop-High, which the whole square the tiers refill again holds too.
    #[test]
    fn the_snow_press_probe_sees_the_press_and_its_trenches() {
        let probes = ScaleBench::parse(PROBES).unwrap();
        let probe = probes.run("snow-press").unwrap();
        assert_eq!(probe.tiers, ["desktop-high", "mobile-high"]);
        // Row, arm, the least on Desktop-High and on Mobile-High, where it's read, and whether it's counted.
        type Seen<'a> = (&'a str, Option<&'a str>, [u64; 2], SeenAt, bool);
        let seen: Vec<Seen<'_>> = (probe.seen.iter())
            .map(|seen| {
                let least = [seen.least_on("desktop-high"), seen.least_on("mobile-high")];
                (seen.row.as_str(), seen.arm.as_deref(), least, seen.at, seen.counted)
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("snow press texels", Some("on"), [32_000, 8_000], SeenAt::P50, false),
                ("snow trenches in view", Some("on"), [1, 1], SeenAt::P50, false),
            ]
        );
        assert!(probe.seen.iter().all(|seen| probe.rows.contains(&seen.row)), "each a row it reads");
    }

    /// M6 N10's combat unit is B5's fight that ships by its exact arguments and frames with the heavy load laid on,
    /// on every tier, read as that fight is.
    #[test]
    fn the_heavy_effects_unit_is_the_fight_that_ships_at_its_caps() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let (heavy, ships) = (batch.run("fight-effects-heavy").unwrap(), batch.run("fight-ships").unwrap());
        let mut args = ships.args.clone();
        args.extend(["--effects-heavy".to_owned(), "on".to_owned()]);
        assert_eq!((&heavy.args, heavy.frames, heavy.trace), (&args, ships.frames, ships.trace));
        assert!(heavy.tiers.is_empty() && heavy.variants.is_empty() && heavy.timed, "every tier, timed");
        assert_eq!(heavy.read, ships.read);
    }

    /// M6 P7's probes are the batch's `party-kinds` and B5's fight that ships by their exact arguments and frames, on
    /// the two phone tiers, the shipping frame against each half-precision arm.
    #[test]
    fn the_half_precision_probes_are_the_party_fight_and_the_fight_that_ships() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        for (name, unit) in [("half-precision", "party-kinds"), ("half-precision-ships", "fight-ships")] {
            let (probe, base) = (probes.run(name).unwrap(), batch.run(unit).unwrap());
            assert_eq!((&probe.args, probe.frames), (&base.args, base.frames), "{name}");
            assert_eq!(probe.tiers, ["mobile-high", "mobile-low"], "{name}");
            let arms: Vec<(&str, Vec<&str>)> = probe
                .variants
                .iter()
                .map(|variant| (variant.name.as_str(), variant.args.iter().map(String::as_str).collect()))
                .collect();
            let arm = |name: &'static str| (name, vec!["--half-precision", name]);
            assert_eq!(arms, [("off", vec![]), arm("upscaler"), arm("character"), arm("both")], "{name}");
        }
    }

    /// M6 E1's probe is B5's fight that ships by its exact arguments too, on Desktop-Low and Mobile-Low (which culls
    /// on it), the shipping view test against every effect drawn.
    #[test]
    fn the_effects_view_test_probe_is_the_fight_that_ships() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, ships) = (probes.run("effects-view-test").unwrap(), batch.run("fight-ships").unwrap());
        assert_eq!((&probe.args, probe.frames), (&ships.args, ships.frames));
        assert_eq!(probe.tiers, ["desktop-low", "mobile-low"]);
        let arms: Vec<(&str, &[String])> =
            probe.variants.iter().map(|variant| (variant.name.as_str(), variant.args.as_slice())).collect();
        let off = ["--effects-view-test".to_owned(), "off".to_owned()];
        assert_eq!(arms, [("on", &[][..]), ("off", &off[..])]);
    }

    /// M6 F7's probe is B5's fight that ships by its exact arguments too, under the pause one screen deep and three,
    /// each with the scene held against drawn, on the two tiers its kill line names.
    #[test]
    fn the_hold_under_menus_probe_is_the_fight_that_ships_under_the_pause() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (probe, ships) = (probes.run("hold-under-menus").unwrap(), batch.run("fight-ships").unwrap());
        assert_eq!((&probe.args, probe.frames), (&ships.args, ships.frames));
        assert_eq!(probe.tiers, ["mobile-low", "desktop-high"]);
        let names: Vec<&str> = probe.variants.iter().map(|variant| variant.name.as_str()).collect();
        assert_eq!(names, ["one-on", "one-off", "three-on", "three-off"]);
        for variant in &probe.variants {
            let off = variant.args.windows(2).any(|pair| pair == ["--hold-under-menus", "off"]);
            assert_eq!(off, variant.name.ends_with("off"), "{}", variant.name);
            assert_eq!(variant.args.iter().any(|arg| arg == "--ui-under"), variant.name.starts_with("three"));
        }
        // F7's line reads the held frames' own row (M6 Z2b), beside the frame's.
        assert!(probe.rows.iter().any(|row| row == "gpu held frame"), "{:?}", probe.rows);
        assert!(probe.read.contains(&Read::Gpu));
    }

    /// M6 Z2b's probe for H8b: the river's fall in H8a's light, `water-look`'s arms and tiers on the `falls` walk at
    /// its hour, which parses and plans, each tier's round's arms in one sitting. H8d adds two arms over `on`, the
    /// look without the bank's copy (`bank-off`) and without the falls' sheet (`sheet-off`).
    #[test]
    fn the_falls_probe_is_the_water_looks_arms_at_the_river_fall() {
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (falls, look) = (probes.run("water-look-falls").unwrap(), probes.run("water-look").unwrap());
        let arms = |run: &Run| -> Vec<(String, Vec<String>)> {
            run.variants.iter().map(|variant| (variant.name.clone(), variant.args.clone())).collect()
        };
        let (falls_arms, look_arms) = (arms(falls), arms(look));
        assert_eq!(falls_arms[..2], look_arms[..]);
        let over_on = |flag: &str| {
            let mut args = look_arms[0].1.clone();
            args.extend([flag.to_owned(), "off".to_owned()]);
            args
        };
        assert_eq!(
            falls_arms[2..],
            [
                ("bank-off".to_owned(), over_on("--water-bank")),
                ("sheet-off".to_owned(), over_on("--water-sheet"))
            ]
        );
        assert_eq!(
            (&falls.tiers, &falls.read, &falls.settles),
            (&look.tiers, &look.read, &vec!["H8b".to_owned(), "H8d".to_owned()])
        );
        assert!(falls.args.windows(2).any(|pair| pair == ["--zone-walk", "falls"]), "{:?}", falls.args);
        let hour = |run: &Run| {
            run.args.windows(2).find(|pair| pair[0] == "--time-of-day").map(|pair| pair[1].clone())
        };
        assert_eq!(hour(falls), hour(look));
        assert!(falls.rows.iter().any(|row| row == "gpu main"), "H8a's lines read `gpu main`");
        assert!(falls.stands.is_some(), "it stands at the fall");
        let index = probes.runs.iter().position(|run| run.name == "water-look-falls").unwrap();
        let units: Vec<Unit> = probes.units(None).into_iter().filter(|unit| unit.run == index).collect();
        assert_eq!(units.len(), falls.tiers.len() * falls.variants.len() * probes.rounds as usize);
        let sittings = probes.sittings(None);
        for unit in &units {
            let held = sittings.iter().find(|sitting| sitting.units.contains(unit)).expect("planned");
            let arms = units.iter().filter(|arm| (arm.tier, arm.round) == (unit.tier, unit.round));
            assert!(arms.into_iter().all(|arm| held.units.contains(arm)), "{}", unit.name);
        }
    }

    /// Each probe of the party fight or the district's stands on the batch's unit by its exact arguments, so its
    /// base arm is the batch's row: `party-kinds` and `district-fight`, at night with the probes pinned off.
    #[test]
    fn the_probes_fights_are_the_batchs_by_their_arguments() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(PROBES).unwrap();
        let (party, district) = (batch.run("party-kinds").unwrap(), batch.run("district-fight").unwrap());
        for run in [
            "pk-terms",
            "pk-scale",
            "pk-scale-mh",
            "pk-lods",
            "pk-switches",
            "received-slots-party",
            "character-cleanups",
        ] {
            let probe = probes.run(run).unwrap();
            assert_eq!((&probe.args, probe.frames), (&party.args, party.frames), "{run}");
        }
        for run in [
            "df-terms",
            "df-switches",
            "fight-springs",
            "fight-springs-interval",
            "fight-springs-wind",
            "mh-ao-fight",
            "fight-pool",
            "received-slots",
            "hull-shadow",
            "character-cleanups-district",
            "metal-fx-spatial",
        ] {
            let probe = probes.run(run).unwrap();
            assert_eq!((&probe.args, probe.frames), (&district.args, district.frames), "{run}");
        }
        // M5's void Desktop-High rows, by the batch's arguments.
        for (probe, of) in
            [("tour-night-dh", "tour-night"), ("capsule-bins-dh", "capsule-bins"), ("lods-dh", "lods")]
        {
            let (probe, of) = (probes.run(probe).unwrap(), batch.run(of).unwrap());
            assert_eq!((&probe.args, probe.frames), (&of.args, of.frames), "{}", probe.name);
            assert_eq!(probe.tiers, ["desktop-high"]);
        }
        // M6 E3's pairs are B4's daylight units by their exact arguments and frames, so their `before` arm prices
        // the lookup those units' `both` read; and F3's day arm is the tour at midday by them too.
        for (probe, of) in [
            ("probe-lookup", "district-fight-day-probes"),
            ("probe-lookup-tour", "tour-day-probes"),
            ("mh-ao-day", "tour-day-probes"),
        ] {
            let (probe, of) = (probes.run(probe).unwrap(), batch.run(of).unwrap());
            assert_eq!((&probe.args, probe.frames), (&of.args, of.frames), "{}", probe.name);
        }
        // Every probe in the district but the fight that ships and the tour at midday (J6b's, by J6's walks) pins the
        // probe grid and the reflection probes off, and M6 E3's and E4's, which price the grid's lookup and the
        // reflection probes' show and so read them as B4's `-probes` units' `both` arm does, and M6 W10's `ssr`, whose
        // trace falls back to the reflection probes, so prices it against them (B4's district with probes).
        let day = &batch.run("tour-day").unwrap().args;
        for run in probes.runs.iter().filter(|run| run.args != *day) {
            let zone = run.args.windows(2).any(|pair| pair[0] == "--zone" && pair[1].starts_with("district"));
            let fight = run.args.iter().any(|arg| arg.ends_with("/district-encounter.sreplay"));
            let reads_the_probes = run.settles == ["E3"] || run.settles == ["E4"] || run.settles == ["W10"];
            if (zone || fight) && !reads_the_probes {
                let pinned = |flag: &str| run.args.iter().any(|arg| arg == flag);
                assert!(pinned("--no-probe-grid") && pinned("--no-reflection-probes"), "{}", run.name);
            }
        }
    }

    /// M6 B5's fight that ships is B4's day fight with the cues on and the ultimate's replay, on every tier, unpinned;
    /// its cut-in's pair is that fight over the cut-in's ticks with cut-ins played and cut off, and its counted run
    /// that fight a frame in seven, so all three draw the same fight.
    #[test]
    fn the_fight_that_ships_is_the_day_fight_with_its_cues_and_ultimate() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let day = manifest.run("district-fight-day").unwrap();
        let ships = manifest.run("fight-ships").unwrap();
        let mut expected: Vec<String> = day
            .args
            .iter()
            .map(|arg| arg.replace("/district-encounter.sreplay", "/district-ultimate.sreplay"))
            .collect();
        let at = expected.iter().position(|arg| arg == "--no-hot-reload").unwrap();
        expected.insert(at, "--cues".to_owned());
        assert_eq!(ships.args, expected);
        assert!(ships.tiers.is_empty() && ships.trace && ships.timed, "every tier, traced, timed");
        assert!(
            !ships.args.iter().any(|arg| arg.starts_with("--no-probe") || arg == "--no-reflection-probes")
        );
        let cutin = manifest.run("fight-ships-cutin").unwrap();
        let ticks = cutin.args.iter().position(|arg| arg == "--bench-ticks").expect("its ticks");
        assert_eq!(cutin.args[..ticks], ships.args[..]);
        assert_eq!(cutin.args.len(), ticks + 2, "the ticks last");
        let arms: Vec<(&str, &[String])> =
            cutin.variants.iter().map(|variant| (variant.name.as_str(), variant.args.as_slice())).collect();
        assert_eq!(arms, [("on", &[][..]), ("off", &["--cutins".to_owned(), "off".to_owned()][..])]);
        assert!(cutin.tiers.is_empty() && cutin.serves.contains(&3), "a pair on every tier");
        let counted = manifest.run("counted-ships").unwrap();
        assert_eq!(counted.args[..2], ["--draw-every", "7"]);
        assert_eq!(counted.args[2..], ships.args[..]);
        assert!(!counted.timed && counted.read.contains(&Read::Pipelines));
    }

    /// Z1's counting walks count the crowd the timed walks draw: the proving hub's crowd mounted, the ambient
    /// characters on, as `streaming` and the exit walk have them.
    #[test]
    fn the_counting_walks_count_the_crowd() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        for run in manifest.runs.iter().filter(|run| run.name == "counted" || run.name == "counted-streaming")
        {
            assert!(run.args.windows(2).any(|pair| pair == ["--mount", "zone_proving_hub"]), "{}", run.name);
            assert!(run.args.windows(2).any(|pair| pair == ["--ambient", "on"]), "{}", run.name);
        }
    }

    /// M6 W1's nature units are named from the start, every one in the nature zone, all after every earlier
    /// unit in the manifest; and the storm, blizzard and sandstorm arms name their states. V4's cave mouth comes
    /// after W1's, and W1b's every-feature walk last. Since M6 Z3 a sitting holds one kind of run, its heaviest
    /// calibrating and its judged units first, so an earlier unit's place moves when they come (`nature-fight` is a
    /// fight): every earlier unit is still planned once, and none shares a nature sitting.
    #[test]
    fn the_nature_units_come_after_every_earlier_unit() {
        const NATURE: [&str; 11] = [
            "nature-walk",
            "nature-rain",
            "nature-fight",
            "nature-forest",
            "nature-coast",
            "nature-storm-effects",
            "counted-nature",
            "nature-valley",
            "nature-cave",
            "nature-cave-mouth",
            "nature-all",
        ];
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let first = manifest.runs.iter().position(|run| NATURE.contains(&run.name.as_str())).unwrap();
        let names: Vec<&str> = manifest.runs[first..].iter().map(|run| run.name.as_str()).collect();
        assert_eq!(names, NATURE, "together, last");
        for run in &manifest.runs[first..] {
            let zone = run.args.windows(2).any(|pair| pair == ["--zone", "nature"]);
            let fight = run.args.iter().any(|arg| arg.ends_with("/nature-encounter.sreplay"));
            assert!(zone || fight, "{} stands in the nature zone", run.name);
            assert!(run.tiers.is_empty(), "{} runs on every tier", run.name);
        }
        let rain = manifest.run("nature-rain").unwrap();
        let states: Vec<&[String]> = rain.variants.iter().map(|variant| variant.args.as_slice()).collect();
        for (state, args) in ["storm", "blizzard", "sandstorm"].iter().zip(&states) {
            assert_eq!(*args, ["--weather-state", state], "{state}");
        }
        // The snow arm lays the snow's shares too, for the cover (M6 V5).
        assert_eq!(states[3], ["--weather-state", "snow", "--weather", "0.1,0,0.8,0,0.2"]);

        let mut earlier = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        earlier.runs.truncate(first);
        let after = manifest.sittings(None);
        for unit in earlier.units(None) {
            let holding: Vec<&Sitting> = after
                .iter()
                .filter(|sitting| sitting.units.iter().any(|other| other.name == unit.name))
                .collect();
            assert_eq!(holding.len(), 1, "{} is planned once", unit.name);
            assert_ne!(holding[0].kind, Kind::Nature, "{} shares no nature sitting", unit.name);
        }
    }

    /// Rates change the manifest digest, stated lengths and sittings (M6 B10c). The same runs
    /// keep their unit names and arguments under either machine's rates.
    #[test]
    fn the_planning_figures_move_no_units_name_or_arguments() {
        for text in
            [include_str!("../../../../bench/scale.ron"), include_str!("../../../../bench/probes.ron")]
        {
            let studio = ScaleBench::parse(text).unwrap();
            let mut macbook = ScaleBench::parse(text).unwrap();
            for (tier, rate) in macbook.tiers.iter_mut().zip([90, 90, 170, 85]) {
                (tier.frames_a_second, tier.startup_seconds) = (rate, 12);
            }
            let (now, before) = (studio.every_unit(None), macbook.every_unit(None));
            let names = |units: &[Unit]| units.iter().map(|unit| unit.name.clone()).collect::<Vec<_>>();
            assert_eq!(names(&now), names(&before), "{}", studio.title());
            for (unit, old) in now.iter().zip(&before) {
                let args = studio.args(unit, None, "{replays}", Some("trace.csv"));
                assert_eq!(args, macbook.args(old, None, "{replays}", Some("trace.csv")), "{}", unit.name);
            }
            let stated = |units: &[Unit]| units.iter().map(|unit| u64::from(unit.seconds)).sum::<u64>();
            assert!(stated(&now) < stated(&before), "the Mac Studio states shorter units");
        }
    }

    /// A device's deadline is its own (M6 B10c): for every unit a device walks (`bench-scale device`'s, and the phone
    /// session's arms, a round of any run on the phones' tiers) in both manifests, it is at least what the MacBook's
    /// figures gave it, four times their length and 600 s, whatever this Mac's figures say; and the phone session's
    /// every-feature walk ends inside it on a phone drawing 15 frames a second after a 30 s load.
    #[test]
    fn a_devices_deadline_never_shrinks_with_this_macs_figures() {
        for text in
            [include_str!("../../../../bench/scale.ron"), include_str!("../../../../bench/probes.ron")]
        {
            let studio = ScaleBench::parse(text).unwrap();
            let mut macbook = ScaleBench::parse(text).unwrap();
            for (tier, rate) in macbook.tiers.iter_mut().zip([90, 90, 170, 85]) {
                (tier.frames_a_second, tier.startup_seconds) = (rate, 12);
            }
            let units = |manifest: &ScaleBench| {
                let devices =
                    (0..manifest.devices.len()).flat_map(|device| manifest.on_device(device, &[], None));
                let phones = manifest.runs.iter().flat_map(|run| {
                    manifest.one_round(&run.name, Cook::Mobile, "phone", None).unwrap_or_default()
                });
                devices.chain(phones).collect::<Vec<_>>()
            };
            let (now, before) = (units(&studio), units(&macbook));
            assert_eq!(now.len(), before.len());
            assert!(!now.is_empty(), "{} has device units", studio.title());
            for (unit, old) in now.iter().zip(&before) {
                assert_eq!(unit.name, old.name);
                let base = std::time::Duration::from_secs(u64::from(old.seconds) * 4 + 600);
                assert!(
                    studio.device_deadline(unit, None) >= base,
                    "{}: under the MacBook's deadline",
                    unit.name
                );
            }
        }
        let probes = ScaleBench::parse(include_str!("../../../../bench/probes.ron")).unwrap();
        for unit in probes.one_round("phone-nature", Cook::Mobile, "phone", None).unwrap() {
            let (run, tier) = (&probes.runs[unit.run], &probes.tiers[unit.tier]);
            let frames = u64::from(probes.frames(run, tier, None) * run.phases);
            let walk = std::time::Duration::from_secs(30 + frames.div_ceil(15));
            assert!(walk < probes.device_deadline(&unit, None), "{} at 15 frames a second", unit.name);
        }
    }
}
