//! The scale lane, behind `cargo xtask counts` (M5 X4): the benchmark's `ci` preset, the district's tour and
//! the nature zone's walk (M6 W1, [`NATURE`]), walked by the sandbox's zone walk bench at fixed settings, and
//! what each walk counted held to a committed table (`tests/counts/district-ci.txt`, [`table`]). Beside them,
//! two walks for what no tour reaches (M6 Z3): exit test 15's day ([`EXIT_DAY`]: the storm, the cave, the snow and
//! the aurora) and the fight that ships with combat's effects at their caps ([`EFFECTS_HEAVY`], a
//! fight's bench, not a rail).
//!
//! - **Counts, not times.** A walk is `--bench <frames> --draw-every <n>` of a zone's rail on one tier's
//!   settings at one hour: every frame steps, streams, prepares and records, every `n`th runs its graph, and
//!   the bench logs what the frames it drew submitted (`count row`), what the load built and what the zone
//!   placed ([`WALK_ROWS`]). The walk draws without simulating, so the same build draws the same frames on any
//!   machine at any load: no GPU time is read, and none is a result. The walk holds at the tour's start through
//!   the bench's warm-up and counts from its first step, which is drawn (M5 Z3): before, the warm-up walked the
//!   first 6 m uncounted.
//! - **Every row is exact,** held both ways: a count that goes down fails too, until the change that lowered
//!   it writes it down. Two things made the timing-paced rows exact: a counting bench sees every texture whole,
//!   as a capture does (the sandbox's `--draw-every`), so the texture pool's bytes and what the asset server
//!   admitted, held back and had waiting don't depend on when a read finishes; and the bytes uploaded during
//!   the walk, which did (an asset's late upload landed inside one walk in sixteen on an M5), aren't a row.
//!   The table can still hold a row under a ceiling ([`CEILINGS`]), for a row that can't be made exact.
//! - **Only what no timing moves is held.** The rows that follow the order the district's cells arrived in
//!   (the materials and vertex buffers a pass binds) and eye adaptation's offset, read back a few frames late
//!   ([`REPORTED`]), are in `counts.txt` and the table's header says why, but no walk is held to them.
//! - **The radius.** The `ci` district is 128 m square: the desktop tiers' 256 m place all of it at the load,
//!   and the phones' 128 m place its far cells as the tour nears them, 32 entities a frame within a frame's
//!   time budget. Which frame a cell lands on came out the same in every run on an M5, at loads of 14 to 19,
//!   though a walk now and then spent its budget on a frame or two (four of the 24 walks of three runs,
//!   none of whose counts moved). A frame over the budget is timing, not a count, so it isn't a row; but a walk whose
//!   counts moved and that went over says so beside them, since a cell may have landed late.
//! - **A walk's worker count is the walk's** ([`COMPUTE_THREADS`]): the jobs a frame's animation splits into follow
//!   the compute pool's threads, so a walk fixes them, and what it counts is the scene's, not the machine's.
//! - **A family on another architecture holds the table plus its differences** ([`differences`]): the table is
//!   taken on an M5's Metal (aarch64), and lavapipe on x86-64 Linux counts a few rows differently by design (the
//!   crowd's presentation arithmetic, `sapphire_math::det`'s scope), each written down with its reason in
//!   `tests/counts/district-ci-<family>.txt`. Without `--differences` the table holds exactly.
//! - Each walk's sandbox writes `<out>/<walk>.log` and every frame it measured to `<out>/<walk>.csv`
//!   (`--bench-trace`, [`Walk::trace`]: its counts frame by frame, the pipelines each mesh pass set among
//!   them, so two families' walks can be told apart by frame), has a deadline, and the run writes what it saw
//!   as a table, `<out>/counts.txt`, which CI uploads with the logs and traces. [`Mode::Update`] rewrites the
//!   table's rows for the walks it ran, and [`refresh_differences`] a differences file from such a folder,
//!   walking nothing. What a walk that drew but failed counted is there to read, under a header line that says so
//!   (`UNSOUND`), and is never refreshed from.

pub mod differences;
pub mod table;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sapphire_time::Stopwatch;

use self::differences::Differences;
use self::table::{Counted, Key, Reading, Table};
use crate::scale::log::{Log, fields, message};
use crate::scenes::{Mode, log_tail, run_with_deadline};

/// The preset the lane walks.
pub const PRESET: &str = "ci";
/// How long a walk may take before it's stopped and fails: over the 15 minutes CI gives a walk's job (its walks
/// took 2.7 to 4.5 minutes on lavapipe, M5 X4's first nightly).
pub const DEFAULT_WALK_TIMEOUT: Duration = Duration::from_secs(20 * 60);
/// The compute pool's threads every walk runs with (`--compute-threads`): a walk's worker count is part of the
/// walk, so what it counts is the scene's and not the machine's (a frame's animation jobs are two a thread,
/// `sapphire_anim::evaluate_all`). Three and not one, so a counted walk still crosses threads; a 2-core runner
/// carries three.
pub const COMPUTE_THREADS: u32 = 3;
/// What a ceiling row's ceiling is over what `--update` saw: five fourths.
pub const HEADROOM: (u64, u64) = (5, 4);

/// The rows held under a ceiling rather than exactly, at [`HEADROOM`] over what `--update` saw: none today, since
/// every row the walks log was made exact (see the module docs).
pub const CEILINGS: [&str; 0] = [];

/// Rows the walks log that the lane reports, in `counts.txt`, and doesn't hold, each with why: their counts
/// follow the order cells arrived in, which is timing. The streamer places a place's entities once its meshes
/// have landed, nearest first among those that have, within a frame's time budget, so the instance slots, and
/// with them the order the main view and the prepasses draw a group's draws in, follow when each read
/// finished, on the desktops at the load as on the phones mid-walk. Rebinding a material, mesh stream or
/// offset depends on the preceding draw. Meshes in one slab can share bindings. Draws, instances,
/// triangles and the pipelines set, once per group drawn, don't depend on the order, and are held.
/// Eye adaptation's offset rows (M6 V4) are read back from the GPU one to three frames late, by when a map
/// callback fires, so which frame each drawn frame's reading is follows timing too.
pub const REPORTED: [(&str, &str); 4] = [
    ("materials bound", "bound when the next draw's material differs, so it follows the draws' order"),
    ("vertex buffers bound", "bound when the next draw's mesh differs, so it follows the draws' order"),
    (
        "adaptation opened milli-ev",
        "read back a few frames late, by when the map lands, so it follows timing",
    ),
    (
        "adaptation closed milli-ev",
        "read back a few frames late, by when the map lands, so it follows timing",
    ),
];

/// One walk of the lane: a zone's rail, or a fight, at a tier's settings and an hour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Walk {
    /// Its name in the table: the tour's prefix ([`Tour::prefix`]), the tier, then the hour's key ([`key`]).
    pub name: &'static str,
    pub tier: &'static str,
    /// `--time-of-day`: dusk's key, 19:45 (18:45 for the every-feature walk), night's, 23:00 (the moonlit leg's
    /// 21:00, M6 V16b), the exit day's morning, 07:00, or the fight's noon, 13:00.
    pub time_of_day: &'static str,
    /// The zone and rail it walks, or the fight it plays.
    pub tour: Tour,
}

/// What a walk plays: a zone's rail, or a recorded fight (M6 Z3), whose `--replay` is one of [`Tour::files`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Course {
    /// `--zone <zone> --zone-walk <rail>`: the benchmark zone's stem and its rail.
    Zone { zone: &'static str, rail: &'static str },
    /// A fight's bench (`--arena --replay`), its arguments in [`Tour::extra`] and [`Tour::files`].
    Fight,
}

/// A zone the lane walks or a fight it plays, and how: its rail, its frames and what else the walk mounts or
/// leaves out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tour {
    pub course: Course,
    /// `--bench`: the frames the walk runs.
    pub frames: u32,
    /// What a walk's name starts with: nothing for the district, whose walks were named before there was
    /// another zone, `nature-` for the nature zone's.
    pub prefix: &'static str,
    /// The arguments after the shared ones.
    pub extra: &'static [&'static str],
    /// Arguments naming a file of the repository, each a flag and its path from the repository's root
    /// ([`Paths::repository`]), which the run joins: the exit day's weather plan, a fight's replay.
    pub files: &'static [(&'static str, &'static str)],
    /// Whether it needs the sandbox's `dev` build ([`Paths::dev_sandbox`]): `--effects-heavy` is a dev switch.
    pub dev: bool,
}

/// The frames each district walk runs: the whole tour, 372 m at the game's run speed of 6 m/s, one step a
/// frame, and the frames a 30 Hz tier takes at two steps a frame after it reach the tour's end and stand there.
pub const FRAMES: u32 = 3_720;
/// The frames each nature walk runs (M6 W1): the whole `walk` rail, about 790 m from the north meadow down the
/// river's west bank and past the lake into the clearing the fight stands in, at the run speed, a step a frame.
pub const NATURE_FRAMES: u32 = 7_980;

/// The district's tour (M5 X4), with the crowd the timed walks draw (M5 Z3: the proving hub's mounted, the
/// ambient characters on), and without its probe grid and reflection probes, as M5 counted it (M6 B4; the day
/// units of `bench/scale.ron` draw them).
pub const DISTRICT: Tour = Tour {
    course: Course::Zone { zone: "district", rail: "tour" },
    frames: FRAMES,
    prefix: "",
    extra: &["--mount", "zone_proving_hub", "--ambient", "on", "--no-probe-grid", "--no-reflection-probes"],
    files: &[],
    dev: false,
};

/// The nature zone's walk (M6 W1): terrain cells, trees, grass and water under its probe grid and reflection
/// probes, in the rain its weather plan has from 19:00. No crowd: the zone has none.
pub const NATURE: Tour = Tour {
    course: Course::Zone { zone: "nature", rail: "walk" },
    frames: NATURE_FRAMES,
    prefix: "nature-",
    extra: &[],
    files: &[],
    dev: false,
};
/// The frames each every-feature walk runs (M6 W1b): the whole `all` rail, about 4,430 m at 32 m/s, 0.53 m a step,
/// to under the sea at its end, and a few frames standing there.
pub const NATURE_ALL_FRAMES: u32 = 8_400;
/// W1's arm with every feature on (M6 W1b): the nature zone's `all` rail through the forest, the frozen pond's ice,
/// the cave, the valley's mist and the coast to under the sea, from 18:45 at 60x, so the weather plan's rain starts
/// fifteen seconds in, every feature as the tier draws it (`bench/scale.ron`'s `nature-all`).
pub const NATURE_ALL: Tour = Tour {
    course: Course::Zone { zone: "nature", rail: "all:32" },
    frames: NATURE_ALL_FRAMES,
    prefix: "nature-all-",
    extra: &["--day-length", "1440"],
    files: &[],
    dev: false,
};
/// Exit test 15's day (M6 Y9, Z3): the nature zone's `day` rail at 32 m/s from 07:00 at 600x under
/// `bench/nature/day.weather_plan.ron`, through a storm starting, a cave entered, the blizzard, a snow region entered
/// and an aurora night, as the sandbox's `exit_runs_day` holds it for hitches. It's what makes the storm's cells, the
/// snow's cover and press, the cloud deck's shadows and the sky's optics count here: no other walk reaches them. And
/// the same strike as `exit_runs_day` lays (`--strike 30,0,600`: 12:00, the storm's middle, straight ahead 600 m out,
/// M6 Z3), since none of the plan's strikes falls on the walk at its seed: `lightning flash` counts its flash, and
/// `vfx mesh layers` its bolt. `world events` stays not exercised: the bolt fires no events.
pub const EXIT_DAY: Tour = Tour {
    course: Course::Zone { zone: "nature", rail: "day:32" },
    frames: 7_000,
    prefix: "exit-",
    extra: &["--day-length", "144", "--strike", "30,0,600"],
    files: &[("--weather-plan", "bench/nature/day.weather_plan.ron")],
    dev: false,
};
/// The fight that ships with combat's effects at their caps (M6 N10, Z3; `bench/scale.ron`'s `fight-effects-heavy`):
/// the district's encounter with the heroine's ultimate at noon, the hub's people about, the cues on and the preset
/// library's combat and magic skills laid on every fighter until three quarters of any cap is taken. Its 1,600
/// frames reach combat's effects, events and lights, textured, stepped and banded sprites, mesh particles,
/// stateless motes, decals, bends and beams, which the walks' rails never meet.
pub const EFFECTS_HEAVY: Tour = Tour {
    course: Course::Fight,
    frames: 1_600,
    prefix: "fight-effects-heavy-",
    extra: &[
        "--arena",
        "--party",
        "--mount",
        "zone_proving_hub",
        "--ambient",
        "on",
        "--hud",
        "live",
        "--cues",
        "--no-hot-reload",
        "--live-link",
        "off",
        "--effects-heavy",
        "on",
    ],
    files: &[("--replay", "tests/replays/district-ultimate.sreplay")],
    dev: true,
};
/// The cooper's yard as its recording plays it (M7 D3b), a step a frame: baskets kicked, a crate pushed, a stack knocked
/// down and barrels rolled, then all of it at rest. So what drawing a zone's props counts is held while they move, while
/// they lie still, and as each is first drawn. No other walk has any.
pub const PROPS: Tour = Tour {
    course: Course::Fight,
    frames: 720,
    prefix: "props-",
    extra: &["--arena", "--hud", "live", "--cues", "--no-hot-reload", "--live-link", "off"],
    files: &[("--replay", "tests/replays/coopers-yard.sreplay")],
    dev: false,
};
/// The frames each moonlit walk runs (M6 V16b): `walk`'s first half, about 380 m down the river's west bank and
/// across the meadow, heading 13° to 20° east of north, so the moon at 21:00 (17° up, 52° east of north) stands
/// just past the frame's top right and her shafts stream into it on every frame drawn.
pub const NATURE_MOON_FRAMES: u32 = 3_800;
/// The nature walk's moonlit leg (M6 V16b): `walk` at 21:00 under a broken deck (`clear:storm@0.15`, the
/// `cloud-shafts-*` goldens' sky), shafts asked by the `cloud-shafts` probe's look, since no shipped day keys any.
/// The one walk whose shafts stream from the moon, through the deck's gaps: `moon shafts` and `cloud shafts` 1 on
/// every drawn frame on the three tiers with shafts, neither on Mobile-Low. Under the nature plan's rain, or a
/// whole storm, every lid keys the moon's disc out, and the sky streams no shafts from a moon it doesn't draw.
/// CI's scale lane walks Desktop-High's, its one guard on both rows.
pub const NATURE_MOON: Tour = Tour {
    course: Course::Zone { zone: "nature", rail: "walk" },
    frames: NATURE_MOON_FRAMES,
    prefix: "nature-moon-",
    extra: &["--weather-state", "clear:storm@0.15", "--shafts-look", "0.35,0.7,1,0.72,0.45"],
    files: &[],
    dev: false,
};
/// Every how many frames a walk draws: a frame in seven, every 0.7 m of the tour at a step a frame, so a
/// software GPU draws 531 of its frames. Seven shares no factor with the renderer's time-sliced work (its
/// quarters, faces and cascades every second or fourth frame), so the frames drawn see every slice.
pub const DRAW_EVERY: u32 = 7;
/// The size the walks draw at. The counts follow it: the levels of detail and the cull of small things judge by
/// a thing's size on screen, and the passes' targets are its size. It is held fixed so the walks compare with
/// each other and with the table; small, because a software GPU's time follows it too. It isn't a tier's size,
/// so the counts compare commits, not a tier's budget at its panel.
pub const SIZE: &str = "320x180";

/// The lane's walks: the district at each tier at dusk and at night, then the nature zone (M6 W1) at each tier
/// at dusk, in its rain, then its every-feature walk (M6 W1b) at each tier, as the rain starts, then exit test 15's
/// day and the fight with effects at their caps (M6 Z3) on Desktop-High and Mobile-Low, the tiers those exit tests
/// judge, then the nature zone's moonlit leg (M6 V16b) at each tier at 21:00, then a yard of props (M7 D3b) on
/// Desktop-High and Mobile-Low. CI walks the desktop tiers' first two
/// nature walks and Desktop-High's moonlit walk on every change, and Desktop-Low's every-feature walk nightly; the
/// rest are the local gate's (`cargo xtask counts`).
pub const WALKS: [Walk; 26] = [
    Walk { name: "desktop-high-dusk", tier: "desktop-high", time_of_day: "19.75", tour: DISTRICT },
    Walk { name: "desktop-high-night", tier: "desktop-high", time_of_day: "23", tour: DISTRICT },
    Walk { name: "desktop-low-dusk", tier: "desktop-low", time_of_day: "19.75", tour: DISTRICT },
    Walk { name: "desktop-low-night", tier: "desktop-low", time_of_day: "23", tour: DISTRICT },
    Walk { name: "mobile-high-dusk", tier: "mobile-high", time_of_day: "19.75", tour: DISTRICT },
    Walk { name: "mobile-high-night", tier: "mobile-high", time_of_day: "23", tour: DISTRICT },
    Walk { name: "mobile-low-dusk", tier: "mobile-low", time_of_day: "19.75", tour: DISTRICT },
    Walk { name: "mobile-low-night", tier: "mobile-low", time_of_day: "23", tour: DISTRICT },
    Walk { name: "nature-desktop-high-dusk", tier: "desktop-high", time_of_day: "19.75", tour: NATURE },
    Walk { name: "nature-desktop-low-dusk", tier: "desktop-low", time_of_day: "19.75", tour: NATURE },
    Walk { name: "nature-mobile-high-dusk", tier: "mobile-high", time_of_day: "19.75", tour: NATURE },
    Walk { name: "nature-mobile-low-dusk", tier: "mobile-low", time_of_day: "19.75", tour: NATURE },
    Walk {
        name: "nature-all-desktop-high-dusk",
        tier: "desktop-high",
        time_of_day: "18.75",
        tour: NATURE_ALL,
    },
    Walk { name: "nature-all-desktop-low-dusk", tier: "desktop-low", time_of_day: "18.75", tour: NATURE_ALL },
    Walk { name: "nature-all-mobile-high-dusk", tier: "mobile-high", time_of_day: "18.75", tour: NATURE_ALL },
    Walk { name: "nature-all-mobile-low-dusk", tier: "mobile-low", time_of_day: "18.75", tour: NATURE_ALL },
    Walk { name: "exit-desktop-high-day", tier: "desktop-high", time_of_day: "7", tour: EXIT_DAY },
    Walk { name: "exit-mobile-low-day", tier: "mobile-low", time_of_day: "7", tour: EXIT_DAY },
    Walk {
        name: "fight-effects-heavy-desktop-high-noon",
        tier: "desktop-high",
        time_of_day: "13",
        tour: EFFECTS_HEAVY,
    },
    Walk {
        name: "fight-effects-heavy-mobile-low-noon",
        tier: "mobile-low",
        time_of_day: "13",
        tour: EFFECTS_HEAVY,
    },
    Walk {
        name: "nature-moon-desktop-high-night",
        tier: "desktop-high",
        time_of_day: "21",
        tour: NATURE_MOON,
    },
    Walk { name: "nature-moon-desktop-low-night", tier: "desktop-low", time_of_day: "21", tour: NATURE_MOON },
    Walk { name: "nature-moon-mobile-high-night", tier: "mobile-high", time_of_day: "21", tour: NATURE_MOON },
    Walk { name: "nature-moon-mobile-low-night", tier: "mobile-low", time_of_day: "21", tour: NATURE_MOON },
    Walk { name: "props-desktop-high-noon", tier: "desktop-high", time_of_day: "13", tour: PROPS },
    Walk { name: "props-mobile-low-noon", tier: "mobile-low", time_of_day: "13", tour: PROPS },
];

/// The key a walk's name ends with for its hour (`--time-of-day`).
pub fn key(time_of_day: &str) -> &'static str {
    match time_of_day {
        "21" | "23" => "night",
        "7" => "day",
        "13" => "noon",
        _ => "dusk",
    }
}

impl Walk {
    /// The sandbox's arguments, but those naming a file of the repository ([`Self::file_args`]).
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = [
            "--bench",
            &self.tour.frames.to_string(),
            "--draw-every",
            &DRAW_EVERY.to_string(),
            "--tier",
            self.tier,
            "--size",
            SIZE,
        ]
        .map(str::to_owned)
        .to_vec();
        if let Course::Zone { zone, rail } = self.tour.course {
            args.extend(["--zone", zone, "--zone-walk", rail].map(str::to_owned));
        }
        args.extend(
            ["--time-of-day", self.time_of_day, "--compute-threads", &COMPUTE_THREADS.to_string()]
                .map(str::to_owned),
        );
        args.extend(self.tour.extra.iter().map(|&arg| arg.to_owned()));
        args
    }

    /// The arguments naming a file of the repository, each joined to `repository`, its root.
    pub fn file_args(&self, repository: &Path) -> Vec<String> {
        let path = |file: &str| repository.join(file).to_string_lossy().into_owned();
        self.tour.files.iter().flat_map(|&(flag, file)| [flag.to_owned(), path(file)]).collect()
    }

    /// Where the walk writes its trace, every frame it measured (`--bench-trace`): beside its log in `out`.
    pub fn trace(&self, out: &Path) -> PathBuf {
        out.join(format!("{}.csv", self.name))
    }

    /// Whether it walks a phone tier, which reads the mobile cook.
    pub fn is_phone(&self) -> bool {
        self.tier.starts_with("mobile")
    }

    /// The cook the walk reads: a phone tier's the mobile one, as a phone would (M5 Z3), a desktop tier's the
    /// desktop one. `None` for a phone tier when no mobile cook was given.
    pub fn content<'p>(&self, paths: &'p Paths) -> Option<&'p Path> {
        if self.is_phone() { paths.mobile_content.as_deref() } else { Some(&paths.content) }
    }
}

/// Where the lane finds and puts things.
pub struct Paths {
    /// The sandbox executable.
    pub sandbox: PathBuf,
    /// Its `dev` build, which a walk whose tour says [`Tour::dev`] needs.
    pub dev_sandbox: Option<PathBuf>,
    /// The repository's root, which a walk naming one of its files ([`Tour::files`]) needs.
    pub repository: Option<PathBuf>,
    /// The desktop cook with the district's pack beside it, and a release manifest naming both: the desktop
    /// tiers' walks read it.
    pub content: PathBuf,
    /// The same for the mobile cook: the phone tiers' walks read it, and need it.
    pub mobile_content: Option<PathBuf>,
    /// The committed table.
    pub table: PathBuf,
    /// A GPU family's differences from the table ([`differences`]): with them a walk is held to the table's
    /// figure plus its difference, without them to the table's.
    pub differences: Option<PathBuf>,
    /// The district's generated sources, whose digest the table's header names: checked when given.
    pub sources: Option<PathBuf>,
    /// The phones' district's generated sources (M5 B6: four materials a cell, a tree of their own), whose digest
    /// the header names beside the desktop's: checked when given.
    pub mobile_sources: Option<PathBuf>,
    /// The walks' logs and what they counted; emptied first.
    pub out: PathBuf,
}

/// Runs `walks` (every walk if empty) and returns one message per row that moved, or, updating, rewrites the
/// table's rows for those walks.
pub fn run(paths: &Paths, mode: Mode, walks: &[String], timeout: Duration) -> Result<Vec<String>, String> {
    let selected = select(walks)?;
    if paths.mobile_content.is_none()
        && let Some(phone) = selected.iter().find(|walk| walk.is_phone())
    {
        return Err(format!("{} reads the mobile cook: give it with --mobile-content", phone.name));
    }
    if paths.dev_sandbox.is_none()
        && let Some(dev) = selected.iter().find(|walk| walk.tour.dev)
    {
        return Err(format!("{} needs the sandbox's dev build: give it with --dev-sandbox", dev.name));
    }
    if paths.repository.is_none()
        && let Some(filed) = selected.iter().find(|walk| !walk.tour.files.is_empty())
    {
        return Err(format!("{} reads the repository's files: give its root with --repository", filed.name));
    }
    if mode == Mode::Update && paths.differences.is_some() {
        return Err(
            "--update rewrites the table from this machine's walks, and takes no --differences: a family's \
                    differences are refreshed from its run's folder (--refresh)"
                .to_owned(),
        );
    }
    let mut inputs = vec![paths.content.as_path(), paths.sandbox.as_path(), paths.table.as_path()];
    inputs.extend(paths.dev_sandbox.as_deref());
    inputs.extend(paths.mobile_content.as_deref());
    inputs.extend(paths.differences.as_deref());
    crate::output_paths::disjoint(&paths.out, &inputs)?;
    let text = fs::read_to_string(&paths.table).or_else(|error| match (mode, error.kind()) {
        (Mode::Update, std::io::ErrorKind::NotFound) => Ok(String::new()),
        _ => Err(format!("failed to read {}: {error}", paths.table.display())),
    })?;
    let table = Table::parse(&text).map_err(|error| format!("{}: {error}", paths.table.display()))?;
    // What the walks are held to: the table, plus a family's differences where given (read before any walk, so a
    // file that doesn't hold fails at once).
    let mut expected = match &paths.differences {
        None => table.clone(),
        Some(path) => differences::apply(&table, &read_differences(path, &table)?),
    };
    measured_zeros(&mut expected);
    let digest = paths.sources.as_deref().map(sources_digest).transpose()?;
    let mobile_digest = paths.mobile_sources.as_deref().map(sources_digest).transpose()?;

    if mode == Mode::Update {
        check_refresh(&table, &selected, digest.as_deref(), mobile_digest.as_deref())?;
    }
    if paths.out.exists() {
        fs::remove_dir_all(&paths.out)
            .map_err(|e| format!("failed to empty {}: {e}", paths.out.display()))?;
    }
    fs::create_dir_all(&paths.out).map_err(|e| format!("failed to create {}: {e}", paths.out.display()))?;
    let mut failures = Vec::new();
    for (what, digest, key) in
        [("district's", &digest, SOURCES), ("phones' district's", &mobile_digest, MOBILE_SOURCES)]
    {
        if let Some(digest) = digest
            && mode == Mode::Compare
            && header_digest(&table.header, key).is_some_and(|written| written != digest)
        {
            failures.push(format!(
                "the {what} sources digest {digest}, where the table was written from {}: a change to the \
                 generator re-baselines the counts (`cargo xtask counts --update`)",
                header_digest(&table.header, key).unwrap_or_default()
            ));
        }
    }
    let mut seen = BTreeMap::new();
    let mut unsound = Vec::new();
    let mut over_budget = Vec::new();
    let mut names = Vec::new();
    let clock = Stopwatch::start();
    for walk in &selected {
        let walked = Stopwatch::start();
        let log = paths.out.join(format!("{}.log", walk.name));
        let sandbox = match walk.tour.dev {
            true => paths.dev_sandbox.as_deref().expect("a dev walk's sandbox was checked above"),
            false => paths.sandbox.as_path(),
        };
        let content = walk.content(paths).expect("a phone walk's cook was checked above");
        let repository = paths.repository.as_deref().unwrap_or(Path::new(""));
        let mut command = crate::scale::bench_command(sandbox, content);
        command
            .args(walk.args())
            .args(walk.file_args(repository))
            .arg("--bench-trace")
            .arg(walk.trace(&paths.out));
        let exit = run_with_deadline(&mut command, &log, timeout)
            .map_err(|e| format!("failed to run the sandbox for {} ({}): {e}", walk.name, log.display()))?;
        let failed = |what: String| {
            format!("{}: {what}; its log, {}, ends:\n{}", walk.name, log.display(), log_tail(&log))
        };
        match exit {
            None => failures.push(failed(format!("timed out after {} s", timeout.as_secs()))),
            Some(exit) if !exit.success() => failures.push(failed(format!("the sandbox failed ({exit})"))),
            Some(_) => {
                names.push(walk.name);
                let text =
                    fs::read_to_string(&log).map_err(|e| format!("failed to read {}: {e}", log.display()))?;
                let log_data = Log::parse(&text);
                let rows = count_rows(&text, &log_data);
                let mut wrong = Vec::new();
                let phase = match walk.tour.course {
                    Course::Fight => "first",
                    Course::Zone { .. } => {
                        if let Some(frames) = log_data.over_budget_frames {
                            over_budget.push((walk.name, frames));
                        } else {
                            wrong.push("missing or malformed over_budget_frames".to_owned());
                        }
                        "drawn"
                    }
                };
                wrong.extend(log_data.pipeline_failures(&[phase]));
                let late = landed_late(&text);
                if late > 0 {
                    wrong.push(format!(
                        "its updates gave up waiting for reads in flight {late} time(s), so what it counted followed \
                         when they landed"
                    ));
                }
                unsound.extend(wrong.iter().map(|what| format!("{UNSOUND}{}: {what}", walk.name)));
                failures.extend(wrong.into_iter().map(failed));
                if rows.is_empty() {
                    failures.push(failed("logged no count rows".to_owned()));
                }
                eprintln!(
                    "walked   {} {:.1} s: {} rows",
                    walk.name,
                    walked.elapsed().as_secs_f64(),
                    rows.len()
                );
                seen.extend(rows.into_iter().map(|(row, reading)| ((walk.name.to_owned(), row), reading)));
            }
        }
    }
    let header = header(
        digest.as_deref().or_else(|| header_digest(&table.header, SOURCES)),
        mobile_digest.as_deref().or_else(|| header_digest(&table.header, MOBILE_SOURCES)),
    );
    // Everything the walks counted goes in `counts.txt`; the table holds all but the rows only reported.
    let counted_header = unsound.into_iter().chain(header.iter().cloned()).collect();
    let counted = table::update(&Table::default(), &seen, &names, counted_header, is_ceiling, HEADROOM);
    seen.retain(|(_, row), _| !is_reported(row));
    let written = paths.out.join("counts.txt");
    fs::write(&written, counted.format())
        .map_err(|e| format!("failed to write {}: {e}", written.display()))?;
    eprintln!(
        "{} walk(s) in {:.1} min; what they counted is in {}",
        selected.len(),
        clock.elapsed().as_secs_f64() / 60.0,
        written.display()
    );
    match mode {
        Mode::Compare => {
            // A counting walk streams by steps (M6 fix): a frame whose streaming took longer than its budget's time
            // still placed what its steps asked, so it's said and never held.
            for (walk, frames) in over_budget.into_iter().filter(|&(_, frames)| frames > 0) {
                eprintln!(
                    "note     {walk}: the zone's streaming took longer than its budget's time on {frames} frame(s), \
                     which a walk streaming by steps doesn't wait on"
                );
            }
            failures.extend(table::compare(&expected, &seen, &names));
        }
        Mode::Update if failures.is_empty() => {
            // What the rewrite changes, before it (M6 Z3): in a file of thousands of rows, a subject that stopped
            // drawing would otherwise go with no word.
            for line in table::compare(&table, &seen, &names) {
                eprintln!("moved    {line}");
            }
            let lost = table::lost(&table, &seen, &names);
            if !lost.is_empty() {
                eprintln!(
                    "LOST     {} row(s) these walks no longer exercise, each a subject gone unseen:",
                    lost.len()
                );
                for line in lost {
                    eprintln!("lost     {line}");
                }
            }
            let updated = table::update(&table, &seen, &names, header, is_ceiling, HEADROOM);
            fs::write(&paths.table, updated.format())
                .map_err(|e| format!("failed to write {}: {e}", paths.table.display()))?;
            eprintln!("updated  {}", paths.table.display());
        }
        Mode::Update => {}
    }
    Ok(failures)
}

/// Reads a family's differences file, checked against `table`.
fn read_differences(path: &Path, table: &Table) -> Result<Differences, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    Differences::parse(&text, table).map_err(|error| format!("{}: {error}", path.display()))
}

/// A cook's single header digest vouches for every retained walk that used it.
/// Check before launching a walk or emptying the previous run's output.
fn check_refresh(
    table: &Table,
    selected: &[Walk],
    desktop: Option<&str>,
    mobile: Option<&str>,
) -> Result<(), String> {
    for (key, digest, phone) in [(SOURCES, desktop, false), (MOBILE_SOURCES, mobile, true)] {
        if digest.is_none() || header_digest(&table.header, key) == digest {
            continue;
        }
        for (name, _) in table.rows.keys() {
            let walk = WALKS
                .iter()
                .find(|walk| walk.name == name)
                .ok_or_else(|| format!("cannot change {key}unknown walk {name} in the table"))?;
            if walk.is_phone() == phone && !selected.contains(walk) {
                return Err(format!(
                    "cannot change {key}{name} would keep old counts. Refresh all walks for this cook together"
                ));
            }
        }
    }
    Ok(())
}

fn measured_zeros(table: &mut Table) {
    // The original exact table spelled a measured pipeline zero "not exercised".
    // Read it as exactly zero on these rows alone, still requiring an explicit reading.
    for ((_, row), value) in &mut table.rows {
        if WALK_ROWS.iter().any(|(line, _, name)| *line == "zone walk" && *name == row.as_str())
            && *value == table::Expected::Exact(Reading::NotExercised)
        {
            *value = table::Expected::Exact(Reading::Counted(Counted::default()));
        }
    }
}

/// Rewrites the differences file at `differences` from finished runs' folders (`folders`, each holding the
/// `counts.txt` a run of the lane wrote, as CI's `scale-lane-<walk>` artifacts do), walking nothing: each walk
/// the folders counted has its lines rewritten against `table`, every other walk's lines are kept, and each line
/// keeps its reason. A folder whose file says that a walk counted wrong is refused. Returns one message per new
/// difference, each written under [`differences::NEEDS_A_REASON`], which the file fails to read with until it's
/// replaced.
pub fn refresh_differences(
    table: &Path,
    differences: &Path,
    folders: &[PathBuf],
) -> Result<Vec<String>, String> {
    let text = fs::read_to_string(table).map_err(|e| format!("failed to read {}: {e}", table.display()))?;
    let mut table_read = Table::parse(&text).map_err(|error| format!("{}: {error}", table.display()))?;
    measured_zeros(&mut table_read);
    let old = match fs::read_to_string(differences) {
        // A reason still owed is kept owed: the refresh writes the placeholder back.
        Ok(text) => Differences::parse_owing(&text, &table_read),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Differences::default()),
        Err(error) => return Err(format!("failed to read {}: {error}", differences.display())),
    }
    .map_err(|error| format!("{}: {error}", differences.display()))?;
    let mut seen: BTreeMap<Key, Reading> = BTreeMap::new();
    for folder in folders {
        let path = folder.join("counts.txt");
        let text =
            fs::read_to_string(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        let mut counted = Table::parse(&text).map_err(|error| format!("{}: {error}", path.display()))?;
        if let Some(why) = counted.header.iter().find_map(|line| line.strip_prefix(UNSOUND)) {
            return Err(format!("{}: {why}. Walk it again before refreshing from it", path.display()));
        }
        measured_zeros(&mut counted);
        for (key, expected) in counted.rows {
            let table::Expected::Exact(reading) = expected else {
                return Err(format!("{}: {} | {} is a ceiling, not a count", path.display(), key.0, key.1));
            };
            if seen.insert(key.clone(), reading).is_some() {
                return Err(format!("{} | {} is counted in more than one folder", key.0, key.1));
            }
        }
    }
    let mut walks: Vec<&str> = seen.keys().map(|(walk, _)| walk.as_str()).collect();
    walks.dedup();
    if walks.is_empty() {
        return Err("the folders counted no walk".to_owned());
    }
    let (fresh, new) = differences::refresh(&table_read, &old, &seen, &walks, is_reported)?;
    fs::write(differences, fresh.format())
        .map_err(|e| format!("failed to write {}: {e}", differences.display()))?;
    eprintln!("refreshed {} from {} walk(s): {}", differences.display(), walks.len(), walks.join(", "));
    Ok(new
        .into_iter()
        .map(|line| format!("{line}: a new difference, which needs its reason in the file"))
        .collect())
}

fn is_ceiling(row: &str) -> bool {
    CEILINGS.contains(&row)
}

fn is_reported(row: &str) -> bool {
    REPORTED.iter().any(|&(reported, _)| reported == row)
}

/// The walks `names` names, in [`WALKS`]' order: every walk if none.
pub fn select(names: &[String]) -> Result<Vec<Walk>, String> {
    if let Some(unknown) = names.iter().find(|name| !WALKS.iter().any(|walk| walk.name == name.as_str())) {
        let known: Vec<&str> = WALKS.iter().map(|walk| walk.name).collect();
        return Err(format!("no walk is called {unknown:?}; the walks are {}", known.join(", ")));
    }
    Ok(WALKS
        .into_iter()
        .filter(|walk| names.is_empty() || names.iter().any(|name| name == walk.name))
        .collect())
}

/// Starts a header line of `counts.txt` for a walk that drew but failed, with why: its counts aren't the scene's.
const UNSOUND: &str = "unsound: ";

/// The header's line naming the desktop's generated sources, and the phones'.
const SOURCES: &str = "sources: ";
const MOBILE_SOURCES: &str = "sources-mobile: ";

/// The header `--update` writes.
fn header(digest: Option<&str>, mobile_digest: Option<&str>) -> Vec<String> {
    let mut header = vec![
        "The benchmark's counts (M5 X4): what CI's scale lane holds each walk of the `ci` preset's district".to_owned(),
        "tour and nature walk (M6 W1) to, a walk a job. A row fails on any change, up or down; an `at most`".to_owned(),
        "row, which none is today, only past its ceiling.".to_owned(),
        "Rewrite it with `cargo xtask counts --update` when a count moves on purpose, and say why in the change.".to_owned(),
        String::new(),
        format!("preset: {PRESET}"),
    ];
    if let Some(digest) = digest {
        header.push(format!(
            "{SOURCES}{digest} (the generated benchmark, FNV-1a 64 over paths, lengths and bytes)"
        ));
    }
    if let Some(digest) = mobile_digest {
        header.push(format!(
            "{MOBILE_SOURCES}{digest} (the phones' benchmark, which the phone tiers' walks read, the same digest)"
        ));
    }
    for tour in [DISTRICT, NATURE, NATURE_ALL, EXIT_DAY, EFFECTS_HEAVY, NATURE_MOON, PROPS] {
        let course = match tour.course {
            Course::Zone { zone, rail } => format!(" --zone {zone} --zone-walk {rail}"),
            Course::Fight => String::new(),
        };
        header.push(format!(
            "{}walks: --bench {} --draw-every {DRAW_EVERY} --size {SIZE}{course} --compute-threads {COMPUTE_THREADS}{}{}{}, at each tier's settings and cook",
            tour.prefix,
            tour.frames,
            tour.extra.iter().map(|arg| format!(" {arg}")).collect::<String>(),
            tour.files.iter().map(|(flag, file)| format!(" {flag} {file}")).collect::<String>(),
            if tour.dev { " (a dev build)" } else { "" },
        ));
    }
    header.push(
        "reported in counts.txt, not held (each follows timing: the draws' order is the order cells arrive in, \
         and a reading lands when its map does):"
            .to_owned(),
    );
    header.extend(REPORTED.iter().map(|(row, why)| format!("  {row}: {why}")));
    header
}

/// The sources digest a table's header names on its line `key` (`SOURCES` or `MOBILE_SOURCES`).
fn header_digest<'h>(header: &'h [String], key: &str) -> Option<&'h str> {
    header.iter().find_map(|line| line.strip_prefix(key)?.split(' ').next())
}

/// A digest of every file under `dir`: FNV-1a 64 over each one's path from `dir`, its length and its bytes, in
/// path order. The generator writes the same bytes on every machine, so this names what it generated.
pub fn sources_digest(dir: &Path) -> Result<String, String> {
    fn files(dir: &Path, root: &Path, into: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
        let entries = fs::read_dir(dir).map_err(|e| format!("failed to read {}: {e}", dir.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| format!("failed to read {}: {e}", dir.display()))?.path();
            if path.is_dir() {
                files(&path, root, into)?;
            } else {
                let relative = path.strip_prefix(root).expect("under the root");
                into.push((relative.to_string_lossy().replace('\\', "/"), path));
            }
        }
        Ok(())
    }
    let mut all = Vec::new();
    files(dir, dir, &mut all)?;
    if all.is_empty() {
        return Err(format!(
            "{} holds no generated sources: `cargo xtask bench-content` makes them",
            dir.display()
        ));
    }
    all.sort();
    let mut hash = Fnv::default();
    for (relative, path) in all {
        let bytes = fs::read(&path).map_err(|e| format!("failed to read {}: {e}", path.display()))?;
        hash.write(relative.as_bytes());
        hash.write(&(bytes.len() as u64).to_le_bytes());
        hash.write(&bytes);
    }
    Ok(format!("{:016x}", hash.0))
}

/// FNV-1a, 64 bits.
struct Fnv(u64);

impl Default for Fnv {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

/// The rows a walk logs once, from its `zone walk` and `streaming` lines: `(line, field, row)`. A pipeline built on
/// first use fails the walk itself (exit test 7), and the table holds the load's pipelines and what it placed.
pub const WALK_ROWS: [(&str, &str, &str); 8] = [
    ("zone walk", "prewarmed", "pipelines prewarmed"),
    ("zone walk", "first_use", "pipelines built on first use"),
    ("zone walk", "rebuilt", "pipelines rebuilt"),
    ("zone walk", "frame_thread", "pipelines built on the frame's thread"),
    ("zone walk", "frame_waits", "frames waiting on a pipeline"),
    ("streaming", "entities", "entities in the zone"),
    ("streaming", "placed", "entities placed"),
    ("streaming", "removed", "entities removed"),
];

/// The rows a walk's log reads: each `count row` (or `count row not exercised`), and [`WALK_ROWS`], one
/// reading each. A pipeline zero was measured, even if no build was needed.
pub fn read_log(text: &str) -> BTreeMap<String, Reading> {
    count_rows(text, &Log::parse(text))
}

fn count_rows(text: &str, log: &Log) -> BTreeMap<String, Reading> {
    let mut rows = BTreeMap::new();
    for line in text.lines() {
        let fields = fields(line);
        let field = |name: &str| fields.iter().find(|(key, _)| *key == name).map(|(_, value)| *value);
        let number = |name: &str| field(name).and_then(|value| value.parse::<u64>().ok());
        if line.contains(" count row not exercised") {
            if let Some(row) = field("row") {
                rows.insert(row.to_owned(), Reading::NotExercised);
            }
        } else if line.contains(" count row ") {
            let (Some(row), Some(p50), Some(p95), Some(worst), Some(total)) =
                (field("row"), number("p50"), number("p95"), number("worst"), number("total"))
            else {
                continue;
            };
            rows.insert(row.to_owned(), Reading::Counted(Counted { p50, p95, worst, total }));
        } else {
            for (label, name, row) in WALK_ROWS {
                if !message(line, label) {
                    continue;
                }
                let count = if label == "zone walk" {
                    let Some(built) = log.pipelines.get("drawn").filter(|_| log.pipeline_errors.is_empty())
                    else {
                        continue;
                    };
                    match name {
                        "first_use" => Some(built.first_use),
                        "frame_thread" => Some(built.frame_thread),
                        "frame_waits" => Some(built.frame_waits),
                        "rebuilt" => Some(built.rebuilt),
                        _ => number(name),
                    }
                } else {
                    number(name)
                };
                if let Some(count) = count {
                    let reading = if count == 0 && label != "zone walk" {
                        Reading::NotExercised
                    } else {
                        Reading::Counted(Counted { p50: count, p95: count, worst: count, total: count })
                    };
                    rows.insert(row.to_owned(), reading);
                }
            }
        }
    }
    rows
}

/// What `sapphire_stage`'s `Content` warns when a counting walk's update stops waiting for the reads in flight
/// (M6 fix, `Content::set_stream_pace`): from there on its counts follow when the reads land, not its steps.
const LANDED_LATE: &str = "reads still in flight after an update's wait for them";

/// How many times a walk's updates gave up waiting for the reads in flight ([`LANDED_LATE`]), from its log.
fn landed_late(text: &str) -> usize {
    text.lines().filter(|line| line.contains(LANDED_LATE)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_log_reads_its_rows() {
        let log = "\
2026-11-14T03:00:00.000000Z  INFO sapphire::sandbox: zone walk frames=3780 streaming_us_p50=0.7 over_budget_frames=0 upload_bytes=33515424 placed=244 prewarmed=56 first_use=0 rebuilt=0 warmed_off_frame=36 frame_thread=0 frame_waits=0
2026-11-14T03:00:00.000000Z  INFO sapphire::sandbox: streaming places=16 active=16 failed=0 entities=244 placed=244 removed=0 peak_us=180.0
2026-11-14T03:00:00.000000Z  INFO sapphire::sandbox: count row phase=\"drawn\" row=\"draw calls\" frames=744 p50=1180 p95=1342 worst=1406 total=456789 worst_tick=300 worst_walked_m=\"30.0\" budget=Some(2500) over_p50=false over_worst=false
2026-11-14T03:00:00.000000Z  INFO sapphire::sandbox: count row not exercised phase=\"drawn\" row=\"lod1+ draws\"
2026-11-14T03:00:00.000000Z  INFO sapphire::sandbox: fight row not exercised phase=\"first\" row=\"script\"
2026-11-14T03:00:00.000000Z DEBUG sapphire::render: zone streaming started
";
        let rows = read_log(log);
        assert_eq!(
            rows["draw calls"],
            Reading::Counted(Counted { p50: 1180, p95: 1342, worst: 1406, total: 456789 })
        );
        assert_eq!(rows["lod1+ draws"], Reading::NotExercised);
        assert_eq!(rows["pipelines built on first use"], Reading::Counted(Counted::default()));
        let once = |count| Reading::Counted(Counted { p50: count, p95: count, worst: count, total: count });
        assert_eq!(rows["pipelines prewarmed"], once(56));
        assert_eq!(rows["entities placed"], once(244), "the streaming line's, not the zone walk's");
        assert_eq!(rows["entities removed"], Reading::NotExercised);
        assert!(!rows.contains_key("script"), "a fight row isn't a count row");
        assert_eq!(rows.len(), 2 + WALK_ROWS.len());
        assert_eq!(Log::parse(log).over_budget_frames, Some(0));
        assert_eq!(
            Log::parse(&log.replace("over_budget_frames=0", "over_budget_frames=2")).over_budget_frames,
            Some(2)
        );
    }

    /// A counting walk whose update stopped waiting for its reads (M6 fix) is named, by each warning in its log.
    #[test]
    fn a_walk_whose_update_gave_up_on_its_reads_is_named() {
        let log = "\
2026-12-11T03:00:00.000000Z  INFO sapphire::stage: zones stream at this pace pace=Steps
2026-12-11T03:00:01.000000Z  WARN sapphire::stage: reads still in flight after an update's wait for them in_flight=2
2026-12-11T03:00:31.000000Z  WARN sapphire::stage: reads still in flight after an update's wait for them in_flight=1
2026-12-11T03:01:00.000000Z  INFO sapphire::sandbox: zone walk frames=3780 over_budget_frames=0
";
        assert_eq!(landed_late(log), 2);
        let clean: String =
            log.lines().filter(|line| !line.contains("WARN")).map(|line| format!("{line}\n")).collect();
        assert_eq!(landed_late(&clean), 0);
    }

    #[test]
    fn the_rows_only_reported_are_named_in_the_header_and_nothing_held_is_among_them() {
        let header = header(Some("0123456789abcdef"), None);
        for (row, why) in REPORTED {
            assert!(is_reported(row) && !is_ceiling(row), "{row}");
            assert!(header.iter().any(|line| line.trim() == format!("{row}: {why}")), "{row} in {header:?}");
        }
        for held in ["draw calls", "pipelines set", "draw instances", "triangles"] {
            assert!(!is_reported(held), "{held}");
        }
        assert_eq!(header_digest(&header, SOURCES), Some("0123456789abcdef"));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_launch_has_no_count_rows_to_compare() {
        let dir = std::env::temp_dir().join(format!("sapphire_counts_failed_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let paths = Paths {
            sandbox: "false".into(),
            content: dir.join("content"),
            table: dir.join("table.txt"),
            out: dir.join("out"),
            repository: None,
            dev_sandbox: None,
            mobile_content: None,
            differences: None,
            sources: None,
            mobile_sources: None,
        };
        let name = WALKS[0].name;
        fs::write(
            &paths.table,
            format!("{name} | draw calls | not exercised\n{name} | joints | not exercised\n"),
        )
        .unwrap();
        let failures = run(&paths, Mode::Compare, &[name.to_owned()], Duration::from_secs(3)).unwrap();
        assert_eq!(failures.len(), 1, "{failures:?}");
        assert!(failures[0].contains("the sandbox failed"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn walks_are_named_by_tier_and_key_and_selected_by_name() {
        assert_eq!(select(&[]).unwrap().len(), WALKS.len());
        let one = select(&["mobile-low-night".to_owned()]).unwrap();
        assert_eq!(one, [WALKS[7]]);
        assert!(select(&["mobile-low".to_owned()]).unwrap_err().contains("no walk is called"));
        for walk in WALKS {
            assert_eq!(walk.name, format!("{}{}-{}", walk.tour.prefix, walk.tier, key(walk.time_of_day)));
            let args = walk.args();
            assert!(args.windows(2).any(|pair| pair == ["--tier", walk.tier]));
            if let Course::Zone { zone, .. } = walk.tour.course {
                assert!(args.windows(2).any(|pair| pair == ["--zone", zone]), "{}", walk.name);
            }
        }
    }

    /// The walks for what no rail reaches (M6 Z3): exit test 15's day reads its weather plan and the fight its
    /// replay from the repository, as the sandbox's tests play them, and the fight needs the dev build; a run
    /// without either refuses before walking.
    #[test]
    fn the_exit_day_and_the_heavy_fight_read_the_repositorys_files() {
        let root = Path::new("repo");
        let day = select(&["exit-desktop-high-day".to_owned()]).unwrap()[0];
        let args = [day.args(), day.file_args(root)].concat().join(" ");
        assert!(args.contains("--zone nature --zone-walk day:32 --time-of-day 7"), "{args}");
        let plan = root.join("bench/nature/day.weather_plan.ron");
        let tail = format!("--day-length 144 --strike 30,0,600 --weather-plan {}", plan.display());
        assert!(args.ends_with(&tail), "the day's own strike, and its plan: {args}");
        let fight = select(&["fight-effects-heavy-mobile-low-noon".to_owned()]).unwrap()[0];
        let args = [fight.args(), fight.file_args(root)].concat().join(" ");
        assert!(!args.contains("--zone"), "{args}");
        assert!(args.contains("--arena") && args.contains("--effects-heavy on"), "{args}");
        assert!(
            args.ends_with(&root.join("tests/replays/district-ultimate.sreplay").display().to_string()),
            "{args}"
        );
        assert!(fight.tour.dev && !day.tour.dev);
        let paths = Paths {
            sandbox: PathBuf::from("sandbox"),
            dev_sandbox: None,
            repository: Some(PathBuf::from("repo")),
            content: PathBuf::from("desktop"),
            mobile_content: Some(PathBuf::from("mobile")),
            table: PathBuf::from("table.txt"),
            differences: None,
            sources: None,
            mobile_sources: None,
            out: PathBuf::from("out"),
        };
        let refused = run(&paths, Mode::Compare, &[fight.name.to_owned()], DEFAULT_WALK_TIMEOUT).unwrap_err();
        assert!(refused.contains("--dev-sandbox"), "{refused}");
        let paths = Paths { dev_sandbox: Some(PathBuf::from("dev")), repository: None, ..paths };
        let refused = run(&paths, Mode::Compare, &[day.name.to_owned()], DEFAULT_WALK_TIMEOUT).unwrap_err();
        assert!(refused.contains("--repository"), "{refused}");
    }

    /// A phone tier's walk reads the mobile cook, as a phone would; a desktop tier's the desktop cook.
    #[test]
    fn the_phone_walks_read_the_mobile_cook() {
        let mut paths = Paths {
            sandbox: PathBuf::from("sandbox"),
            dev_sandbox: None,
            repository: None,
            content: PathBuf::from("desktop"),
            mobile_content: Some(PathBuf::from("mobile")),
            table: PathBuf::from("table.txt"),
            differences: None,
            sources: None,
            mobile_sources: None,
            out: PathBuf::from("out"),
        };
        for walk in WALKS {
            let cook = if walk.tier.starts_with("mobile") { "mobile" } else { "desktop" };
            assert_eq!(walk.content(&paths), Some(Path::new(cook)), "{}", walk.name);
        }
        // Without a mobile cook a desktop walk runs and a phone walk can't, which the run refuses before walking.
        paths.mobile_content = None;
        for walk in WALKS {
            assert_eq!(walk.content(&paths).is_some(), !walk.is_phone(), "{}", walk.name);
        }
        let refused =
            run(&paths, Mode::Compare, &["mobile-low-dusk".to_owned()], DEFAULT_WALK_TIMEOUT).unwrap_err();
        assert!(refused.contains("--mobile-content"), "{refused}");
    }

    /// Every walk fixes its compute pool's threads, so its animation jobs are the scene's, not the machine's.
    #[test]
    fn every_walk_fixes_its_worker_count() {
        for walk in WALKS {
            let threads = COMPUTE_THREADS.to_string();
            assert!(
                walk.args().windows(2).any(|pair| pair == ["--compute-threads", threads.as_str()]),
                "{}",
                walk.name
            );
        }
        assert!(header(None, None).iter().any(|line| line.contains("--compute-threads 3")));
    }

    /// A refresh from a run's folder, as CI uploads it, rewrites that walk's differences and keeps their reasons,
    /// walking nothing.
    #[test]
    fn a_refresh_reads_a_runs_folder() {
        let dir = std::env::temp_dir().join(format!("sapphire_counts_refresh_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("dh")).unwrap();
        let table = dir.join("table.txt");
        fs::write(
            &table,
            "# t\n\ndh | draw calls | p50 10 p95 12 worst 14 total 100\ndh | joints | not exercised\n",
        )
        .unwrap();
        let file = dir.join("differences.txt");
        fs::write(&file, "# d\n\n# Why.\ndh | draw calls | total -5\n").unwrap();
        fs::write(
            dir.join("dh/counts.txt"),
            "# what the walk counted\n\ndh | draw calls | p50 10 p95 12 worst 14 total 93\ndh | joints | not exercised\n\
             dh | materials bound | p50 1 p95 1 worst 1 total 9\n",
        )
        .unwrap();
        let new = refresh_differences(&table, &file, &[dir.join("dh")]).unwrap();
        assert!(new.is_empty(), "{new:?}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "# d\n\n# Why.\ndh | draw calls | total -7\n");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A walk that gave up on its reads counted what landed in time: its run's file says so, and no difference is taken
    /// from it.
    #[test]
    fn a_refresh_refuses_a_walk_that_counted_wrong() {
        let dir = std::env::temp_dir().join(format!("sapphire_counts_unsound_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("dh")).unwrap();
        let table = dir.join("table.txt");
        fs::write(&table, "# t\n\ndh | draw calls | p50 10 p95 12 worst 14 total 100\n").unwrap();
        let file = dir.join("differences.txt");
        let differences = "# d\n\n# Why.\ndh | draw calls | total -5\n";
        fs::write(&file, differences).unwrap();
        fs::write(
            dir.join("dh/counts.txt"),
            "# what the walk counted\n# unsound: dh: its updates gave up waiting for reads in flight 2 time(s)\n\n\
             dh | draw calls | p50 10 p95 12 worst 14 total 40\n",
        )
        .unwrap();
        let refused = refresh_differences(&table, &file, &[dir.join("dh")]).unwrap_err();
        assert!(refused.contains("dh: its updates gave up waiting"), "{refused}");
        assert_eq!(fs::read_to_string(&file).unwrap(), differences);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Each walk writes its trace beside its log, named for the walk (M5 X4), in the folder CI uploads.
    #[test]
    fn each_walk_traces_beside_its_log() {
        for walk in WALKS {
            let trace = walk.trace(Path::new("out"));
            assert_eq!(trace, Path::new("out").join(format!("{}.csv", walk.name)));
            let args = walk.args();
            assert!(!args.iter().any(|arg| arg == "--bench-trace"), "the run adds it, with its folder");
        }
    }

    /// The lane's district walks count the crowd as the timed walks draw it: the proving hub's crowd mounted,
    /// the ambient characters on. The district's eight walks come first and keep their arguments, so their rows
    /// stay the ones M5 took; the nature zone's (M6 W1) follow, under its probes, then its every-feature walks (M6
    /// W1b), exit test 15's day and the fight with effects at their caps (M6 Z3), whose crowd is the hub's too, then
    /// the nature zone's moonlit leg (M6 V16b) and the yard of props (M7 D3b), with no one about.
    #[test]
    fn the_lanes_walks_count_the_crowd() {
        for (at, walk) in WALKS.into_iter().enumerate() {
            let args = walk.args();
            let tour = match at {
                0..8 => DISTRICT,
                8..12 => NATURE,
                12..16 => NATURE_ALL,
                16..18 => EXIT_DAY,
                18..20 => EFFECTS_HEAVY,
                20..24 => NATURE_MOON,
                _ => PROPS,
            };
            assert_eq!(walk.tour, tour, "{}", walk.name);
            let crowd = args.windows(2).any(|pair| pair == ["--mount", "zone_proving_hub"])
                && args.windows(2).any(|pair| pair == ["--ambient", "on"]);
            assert_eq!(crowd, walk.tour == DISTRICT || walk.tour == EFFECTS_HEAVY, "{}", walk.name);
            assert_eq!(
                args.iter().any(|arg| arg == "--no-probe-grid"),
                walk.tour == DISTRICT,
                "{}",
                walk.name
            );
        }
        let district = WALKS[0].args().join(" ");
        assert_eq!(
            district,
            "--bench 3720 --draw-every 7 --tier desktop-high --size 320x180 --zone district --zone-walk tour \
             --time-of-day 19.75 --compute-threads 3 --mount zone_proving_hub --ambient on --no-probe-grid \
             --no-reflection-probes"
        );
    }

    #[test]
    fn a_digest_can_change_only_with_every_retained_walk_of_its_cook() {
        let mut table = Table { header: header(Some("old"), Some("old")), ..Table::default() };
        for walk in WALKS {
            table.rows.insert(
                (walk.name.into(), "triangles".into()),
                table::Expected::Exact(Reading::NotExercised),
            );
        }
        for phone in [true, false] {
            let same: Vec<_> = WALKS.iter().copied().filter(|walk| walk.is_phone() == phone).collect();
            let refresh = |selected: &[Walk], desktop, mobile| {
                check_refresh(&table, selected, Some(desktop), Some(mobile))
            };
            assert!(refresh(&same[..1], "old", "old").is_ok());
            assert!(refresh(&same[..1], "old", "new").is_err());
            assert!(refresh(&same[..1], "new", "old").is_err());
            assert!(refresh(&same, "new", "new").is_err());
            assert_eq!(refresh(&same, "old", "new").is_ok(), phone);
            assert_eq!(refresh(&same, "new", "old").is_ok(), !phone);
            assert!(refresh(&WALKS, "new", "new").is_ok());
        }
    }

    /// The header names both trees the walks read (M5 Z2): the desktop's sources and the phones' (M5 B6), each
    /// read back by its own line, so a change to either generator is caught.
    #[test]
    fn the_header_names_the_phones_sources_beside_the_desktops() {
        let header = header(Some("00000000000000aa"), Some("00000000000000bb"));
        assert_eq!(header_digest(&header, SOURCES), Some("00000000000000aa"));
        assert_eq!(header_digest(&header, MOBILE_SOURCES), Some("00000000000000bb"));
        let older = self::header(Some("00000000000000aa"), None);
        assert_eq!(header_digest(&older, MOBILE_SOURCES), None, "a table written before names none");
    }

    #[test]
    fn the_sources_digest_names_every_file() {
        let dir = std::env::temp_dir().join(format!("sapphire_counts_digest_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("district")).unwrap();
        fs::write(dir.join("district/a.ron"), "a").unwrap();
        fs::write(dir.join("cast.ron"), "b").unwrap();
        let first = sources_digest(&dir).unwrap();
        assert_eq!(sources_digest(&dir).unwrap(), first, "the same files, the same digest");
        fs::write(dir.join("district/a.ron"), "c").unwrap();
        assert_ne!(sources_digest(&dir).unwrap(), first, "a byte changed");
        fs::rename(dir.join("district/a.ron"), dir.join("district/b.ron")).unwrap();
        fs::write(dir.join("district/b.ron"), "a").unwrap();
        assert_ne!(sources_digest(&dir).unwrap(), first, "a file renamed");
        fs::remove_dir_all(&dir).unwrap();
        assert!(sources_digest(&dir).is_err());
    }

    #[test]
    fn both_walk_readers_distinguish_zero_from_an_incomplete_record() {
        let log = "x INFO sapphire::sandbox: zone walk first_use=0 frame_thread=0 frame_waits=0 rebuilt=0";
        for field in ["first_use", "frame_thread", "frame_waits", "rebuilt"] {
            let row = WALK_ROWS.iter().find(|(_, key, _)| *key == field).unwrap().2;
            for count in [0, 7] {
                let text = log.replace(&format!("{field}=0"), &format!("{field}={count}"));
                assert_eq!(Log::parse(&text).pipeline_failures(&["drawn"]).is_empty(), count == 0);
                assert!(matches!(read_log(&text)[row], Reading::Counted(value) if value.total == count));
            }
            for bad in
                [String::new(), format!("{field}="), format!("{field}=x"), format!("{field}=0 {field}=0")]
            {
                let text = log.replace(&format!("{field}=0"), &bad);
                assert!(!read_log(&text).contains_key(row));
                let errors = Log::parse(&text).pipeline_errors;
                assert!(errors.iter().any(|error| error.contains(field)), "{text}: {errors:?}");
            }
        }
        for text in [String::new(), format!("{log}\n{log}"), format!("log message=\"{log}\"")] {
            assert!(!Log::parse(&text).pipeline_failures(&["drawn"]).is_empty());
            assert!(!read_log(&text).contains_key("pipelines rebuilt"));
        }
    }
}
