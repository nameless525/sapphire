//! The batch's report (M5 Z1): a commit's logs turned into the Markdown spec §3.8 takes, each row beside its
//! budget and beside the baseline's, with what is over said plainly.
//!
//! - **Times** are one round's own (M6 B1): a row reads the round a verdict reads, the least p95 of the valid
//!   rounds, named, with that round's p50 and worst frame and the metres walked where it fell. A GPU row leaves out
//!   the rounds the display's 60 Hz lock voids, so every GPU figure a table reads is one a verdict could rest on;
//!   a CPU row reads every round but one a busy machine voids. Where the backend overlaps its passes a GPU pass row's verdict reads its frames
//!   with no upload in flight, so the table prints that figure beside the every-frame one, from the round the
//!   verdict reads, named, and marks only it against the budget (fixed after B1's review, M6 backfill). Beside
//!   them, where they differ, each statistic's least over every round, void ones too (B4's reading, which can
//!   print a frame no round produced), is shown as a diagnostic, never judged. Each
//!   timed run's rounds table prints a row a round: its lock, the lock's floor for the round's slow frames, the
//!   chance of reading it with no lock, and whether it is void. A round that started or ended above the
//!   manifest's load bound is void too, its CPU rows with it (M6 Z3). A pair's GPU pass rows print their frames with no upload in flight beside the
//!   every-frame figure, a diagnostic (M6 Z1, B9's owed figure).
//! - **Work, waits and frames left out** (M6 B3): beside the CPU rows, each span's wall time (the CPU frame, its
//!   record, its wait for the GPU) beside the frame thread's CPU time over it, from one round, and that round's
//!   frames by kind of core; then every round's frames that no row reads (restarts, untimed GPU frames, a plain
//!   bench's warm-up, and since B3's review GPU frames with a pair dropped, which `gpu frame` can't read) as rows
//!   of their own. A log from before them prints neither.
//! - **Counts** of a counting run are exact: every round must read the same. A count that differs is shown with
//!   each round's, each marked against its budget, and on a run of counts alone that isn't streaming it fails
//!   the report, as the scale lane would; a timed walk's may differ, and a round over its budget stays marked.
//! - **Nothing is zero that wasn't read:** a row a run should have and no round logged says `missing`, and a row
//!   the bench logged as not exercised says so.
//! - **Budgets** are the bench's own (spec §3.1 to §3.4, logged beside each row), so nothing is compared with a
//!   budget it wasn't logged against; a Mac is none of §3.1's devices, which the report says once. §3.1's memory
//!   figure and exit test 6's crowd are the manifest's tiers'.
//! - **Verdicts** (the `verdict` module, M5 Z2): one line for each exit test and tier, by the exit run's rules,
//!   and the report fails on any that fails. On Metal they read the bench's `fight row no upload` and
//!   `fight gpu reading` lines beside its rows: the depth-only row, the frames with no upload in flight, the
//!   uploads' cost and the display's lock.
//! - **On the Mac Studio** (the `translated` module, M6 B10): with a reference, every budgeted row judged at its
//!   line times its factor (`scale::reference`), and the report fails on any over it.

mod bursts;
mod recurrence;
pub(super) mod smoke;
pub mod studio;
mod translated;
mod verdict;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use super::limits::{self, LoadLimits};
use super::log::{
    Counted, Entry, Log, MAIN_DEPTH_PREPASS, NoUpload, Timed, percentile, trace_column, trace_samples,
};
use super::manifest::{Device, Kind, Read, Run, ScaleBench, Seen, SeenAt, Tier, Unit};
use super::reference::Reference;
use super::status::Status;

/// Count rows the report's counts table shows, after every row with a budget (spec §3.4's): draws, lights,
/// triangles, skinned vertices, materials.
const COUNTS: [&str; 13] = [
    "main draws",
    "draw calls",
    "draw instances",
    "triangles",
    "main triangles",
    "shadow triangles",
    "skinned instances",
    "skinned vertices",
    "lights",
    "lights dropped",
    "materials bound",
    "lod1+ draws",
    "level switches",
];

/// Count rows the counts table shows only where a round counted them, as the fights with effects do: the effects'
/// pixels (M6 B5), the fill N10 and N12 read, and the effects' view test (M6 E1): effects tested and culled a frame,
/// and whether any frame had every live effect off screen (its worst reads 1; the bench's log has the frames). Beside
/// the pixels, those of the particles they don't see, mesh and stateless (M6 Z3).
const EFFECT_COUNTS: [&str; 6] = [
    "effect pixels",
    "effect mesh particle pixels",
    "effect stateless pixels",
    "effects tested",
    "effects culled",
    "frames with every effect culled",
];

/// The streamer's and admission's rows: exit test 2.
const STREAMING: [&str; 13] = [
    "texture pool bytes",
    "bytes over budget in use",
    "bytes admitted",
    "bytes decoded waiting",
    "reads held",
    "textures in debt",
    "worst texture debt frames",
    "texture levels raised",
    "texture levels lowered",
    "streamed texture bytes",
    "streamed texture pool",
    "texture bytes wanted",
    "texture bytes raised",
];

/// The characters' rows: exit test 5's timed rows and what the frames posed and skinned.
const CAST_TIMED: [&str; 4] = ["animation and ik", "secondary motion", "gpu skinning", "gpu main"];
const CAST_COUNTED: [&str; 8] = [
    "characters animated",
    "poses evaluated",
    "skinned instances",
    "skinned vertices",
    "joints",
    "character prepass draws",
    "outline draws",
    "ambient characters in view",
];

/// The spans a fight's bench reads the thread's CPU time over (M6 B3): each wall row and its `on core` row, shown
/// side by side in a table of their own.
const SPANS: [(&str, &str); 3] =
    [("cpu frame", "cpu frame on core"), ("record", "record on core"), ("gpu wait", "gpu wait on core")];

/// The memory line's fields the report shows, in MiB, and the names it gives them: the memory ledger's rows
/// (`sapphire_render::LEDGER_ROWS`), those since M6 X2 last, and the heap.
const MEMORY: [(&str, &str); 26] = [
    ("process_mib", "Process"),
    ("textures_mib", "Textures"),
    ("resident_textures_mib", "Textures resident in the asset server"),
    ("resident_meshes_mib", "Meshes resident in the asset server"),
    ("mesh_pool_mib", "Mesh pool"),
    ("resident_mib", "Asset server, all"),
    ("heap_mib", "Heap"),
    ("transient_mib", "Transient pool, memoryless attachments as nothing"),
    ("memoryless_mib", "Memoryless attachments, not counted"),
    ("retiring_mib", "Textures retiring"),
    ("staging_mib", "Raises' staging"),
    ("decoded_waiting_mib", "Decoded, waiting for the GPU"),
    ("audio_decoded_mib", "Decoded audio the mixer holds"),
    ("audio_encoded_mib", "Streamed audio, cooked, the mixer holds"),
    ("held_frame_mib", "Held frame under a modal screen"),
    ("effects_atlas_mib", "Effects atlases"),
    ("stamp_atlas_mib", "Footprints' stamp atlas"),
    ("water_mib", "Water bodies' surfaces"),
    ("terrain_gpu_mib", "A zone's terrain on the GPU"),
    (
        "terrain_cpu_mib",
        "A zone's terrain on the CPU: the renderer's tiles and layers' textures, and its ground's layers",
    ),
    ("ground_layers_mib", "Of it, the ground's layers footsteps read"),
    ("planar_reflection_mib", "Characters mirrored in water"),
    ("grass_trail_mib", "Grass's interaction buffer"),
    ("snow_press_mib", "Deep snow's press in that buffer, and the cover patches' lattice window after it"),
    ("froxels_mib", "Froxel fog's grid"),
    ("shadows_mib", "Shadow maps: the cascades' array, the character atlas, the refit map"),
];

/// What the report reads: the manifest, the commit's folder of logs and statuses, and the baseline's folder,
/// laid out the same (the baseline's units named as the runs they stand beside).
pub struct Inputs<'a> {
    pub manifest: &'a ScaleBench,
    pub logs: &'a Path,
    pub baseline: Option<&'a Path>,
    /// The reference that judges each line on the Mac Studio (M6 B10, `report/translated.rs`), if given.
    pub reference: Option<&'a Reference>,
    /// What the folder's commit is called, for the title.
    pub commit: &'a str,
    pub smoke: bool,
}

/// One round's log of a unit.
struct Round {
    round: u32,
    log: Log,
    /// The machine's load, where a timed round read it over its bound as it started, or over its kind's limit as
    /// it ended (M6 Z3, [`super::limits::bounds`]): nothing timed in it counts.
    busy: Option<f64>,
    /// The load a timed round ended at, where it is over the start's bound and no limit holds for its kind (the
    /// window isn't calibrated, `load-limits.ron`): said, voiding nothing, since a bench's own threads raise the
    /// load it leaves.
    end_load: Option<f64>,
    trace: Option<String>,
}

impl Round {
    /// The display's lock the round's GPU phase read, where it read one.
    fn lock(&self) -> Option<Lock> {
        let reading = self.log.gpu_reading.as_ref()?;
        Some(Lock { lock: reading.lock?, slow_frames: reading.slow_frames })
    }

    /// Whether the round's GPU rows are void: by the display's lock (the exit run's rule, M5 Z2) or by a busy
    /// machine (M6 Z3).
    fn void(&self) -> bool {
        self.busy.is_some() || self.lock().is_some_and(Lock::void)
    }

    /// The round's restart's own time in µs (the restart row, M6 B3): the worst of its CPU phase's restarts (`fight
    /// excluded … reason="restart"`), or in a log from before B3 its one restart (`fight phase`'s `restart_us`).
    /// A measured zero costs nothing. A missing duration or zero restart frames
    /// cannot establish the cost. Use the old phase field only on older logs.
    fn restart(&self) -> Option<f64> {
        let reading = if self.log.excluded.is_empty() {
            self.log.restart_us.get("cpu").copied()
        } else {
            self.log
                .excluded
                .iter()
                .find(|((phase, reason), _)| phase == "cpu" && reason == studio::RESTART)
                .filter(|(_, read)| read.frames > 0)
                .and_then(|(_, read)| read.restart_worst)
        };
        reading.filter(|us| us.is_finite() && *us >= 0.0)
    }

    /// Whether a row timed in `phase` counts: the display's lock voids the GPU's rows alone, a busy machine every
    /// one.
    fn valid(&self, phase: &str) -> bool {
        if phase == "gpu" { !self.void() } else { self.busy.is_none() }
    }

    /// The row as a pair reads it, (p50, p95) in µs and the phase it was timed in: a fight bench's row, the GPU's
    /// phase first, or a plain bench's field, which is one figure for both. A row the round didn't exercise cost
    /// nothing in it. `None` where the round is void for it or never logged it.
    fn pair_figure(&self, row: &str) -> Option<(f64, f64)> {
        for phase in ["gpu", "cpu"] {
            match self.log.timed(phase, row) {
                Some(Entry::Read(timed)) => return self.valid(phase).then_some((timed.p50, timed.p95)),
                Some(Entry::NotExercised) => return self.valid(phase).then_some((0.0, 0.0)),
                None => {}
            }
        }
        let value = *self.log.fields.get(row)?;
        (row.contains("_us") && self.valid(phase_of_field(row))).then_some((value, value))
    }
}

/// A round's reading of the display's 60 Hz lock (M5 Z2): the mean resultant length of its slow frames' phases
/// against a 60 Hz period, 0 spread evenly and 1 all at one phase. Beside it (M6 B1, m6-plan §3 "Void rounds"),
/// what chance alone reads from that many frames: its floor and the chance of reading it with no lock.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lock {
    lock: f64,
    /// The frames the lock is read over; 0 in a log from before the bench printed them.
    slow_frames: u64,
}

impl Lock {
    /// The voiding rule (M6 B0, m6-plan §3 "Void rounds"): a lock chance alone reads less than one time in a
    /// hundred ([`verdict::LOCK_CHANCE`]), and in a log with no slow-frame count the fixed 0.10. The bench takes the
    /// highest lock of the periods it tries, so the chance is understated, which voids more, the safe side.
    fn void(self) -> bool {
        match self.chance() {
            Some(chance) => chance < verdict::LOCK_CHANCE,
            None => self.lock >= verdict::LOCK_VOID,
        }
    }

    /// What N slow frames spread evenly by chance read, about 1/√N (the root mean square of the mean resultant
    /// length of N uniform phases), so a short run's honest lock reads higher than a long one's.
    fn floor(self) -> Option<f64> {
        (self.slow_frames > 0).then(|| 1.0 / (self.slow_frames as f64).sqrt())
    }

    /// The chance that N phases spread evenly read a lock at least this high at one period: Rayleigh's test,
    /// with Zar's correction for small N (exact enough from the bench's least of 20 frames). The bench takes the
    /// highest lock of the periods it tries within 0.03% of 1/60 s, so the chance at any of them is somewhat
    /// higher; the run's span, which says how many of those periods are independent, isn't logged.
    fn chance(self) -> Option<f64> {
        if self.slow_frames == 0 {
            return None;
        }
        let n = self.slow_frames as f64;
        let resultant = n * self.lock.clamp(0.0, 1.0);
        let exponent = (1.0 + 4.0 * n + 4.0 * (n * n - resultant * resultant)).sqrt() - (1.0 + 2.0 * n);
        Some(exponent.exp().min(1.0))
    }

    /// "0.205 (floor 0.081 for 154 slow frames, chance 0.001 with no lock)".
    fn describe(self) -> String {
        match (self.floor(), self.chance()) {
            (Some(floor), Some(chance)) => format!(
                "{:.3} (floor {floor:.3} for {} slow frames, chance {} with no lock)",
                self.lock,
                self.slow_frames,
                chance_text(chance)
            ),
            _ => format!("{:.3}", self.lock),
        }
    }
}

/// A chance to the places it's read at: "0.26", "0.004", "< 0.001".
fn chance_text(chance: f64) -> String {
    if chance < 0.001 {
        "< 0.001".to_owned()
    } else if chance < 0.01 {
        format!("{chance:.3}")
    } else {
        format!("{chance:.2}")
    }
}

/// A run's rounds on a tier, one variant: what the tables read from, in round order.
#[derive(Default)]
struct Rounds {
    rounds: Vec<Round>,
}

/// A cell of a timed row, read over the rounds.
enum TimedCell {
    /// One round's own figures, and the round: the one a verdict reads.
    Round(u32, Timed),
    NotExercised,
    Missing,
    /// Every round that read the row is void, by the display's lock or a busy machine: no figure a verdict could
    /// rest on.
    Void,
}

/// A GPU pass row on the frames with no upload in flight, as a verdict reads it where the backend overlaps its
/// passes (M5 Z2).
enum QuietCell {
    /// The round a verdict reads, its figures there and the budget the row was logged against.
    Round(u32, NoUpload, Option<f64>),
    /// Valid rounds read the row, none with a tenth of its timed frames free of uploads: judged on nothing.
    Few,
    /// Every round that read the row is void, by the display's lock or a busy machine.
    Void,
    /// No round read the row.
    Unread,
}

/// A cell of a count row, combined over rounds.
enum CountCell {
    Read(Counted),
    /// Rounds that read differently, each round's.
    Differs(Vec<(u32, Counted)>),
    NotExercised,
    Missing,
}

impl Rounds {
    /// First-seen order across the entire run, including a pass missing in round one.
    fn timed_keys(&self) -> impl Iterator<Item = &super::log::Key> {
        let mut seen = BTreeSet::new();
        self.rounds
            .iter()
            .flat_map(|round| &round.log.timed)
            .map(|(key, _)| key)
            .filter(move |&key| seen.insert(key))
    }

    /// The row as a verdict reads it: the round with the least p95 of those that count ([`Round::valid`]), with that
    /// round's own p50 and worst frame, so the figures are a frame a round produced.
    fn judged(&self, phase: &str, row: &str) -> TimedCell {
        let (mut logged, mut void, mut least) = (false, false, None::<(u32, Timed)>);
        for round in &self.rounds {
            let Some(entry) = round.log.timed(phase, row) else { continue };
            logged = true;
            let Entry::Read(timed) = entry else { continue };
            if !round.valid(phase) {
                void = true;
            } else if least.is_none_or(|(_, least)| timed.p95 < least.p95) {
                least = Some((round.round, timed));
            }
        }
        match least {
            Some((round, timed)) => TimedCell::Round(round, timed),
            None if void => TimedCell::Void,
            None if logged => TimedCell::NotExercised,
            None => TimedCell::Missing,
        }
    }

    /// Whether the backend overlaps its passes, as a round's GPU reading says (Metal's, unless the passes ran
    /// serially, M6 B2): then the verdicts judge a pass row on its frames with no upload in flight and the
    /// prepasses and shadows as one depth-only row.
    fn overlaps(&self) -> bool {
        self.rounds.iter().any(|round| round.log.gpu_reading.as_ref().is_some_and(|reading| reading.overlaps))
    }

    /// A round's pass row on its frames with no upload in flight, where the round counts and at least a tenth of its
    /// timed frames are free of uploads.
    fn quiet_in(round: &Round, phase: &str, row: &str) -> Option<NoUpload> {
        let (timed, free) = round
            .log
            .gpu_reading
            .as_ref()
            .map_or((0, 0), |reading| (reading.timed_frames, reading.no_upload_frames));
        round
            .log
            .no_upload(phase, row)
            .filter(|quiet| !round.void() && free * 10 >= timed && quiet.samples > 0)
    }

    /// A pass row as a verdict reads it where the backend overlaps its passes: on the frames with no upload in
    /// flight, the least p95 over the valid rounds with at least a tenth of their timed frames free of uploads,
    /// with that round's own p50. The verdict and the tables both read it here, so they can't disagree.
    fn quiet(&self, phase: &str, row: &str) -> QuietCell {
        let (mut few, mut void, mut least) = (false, false, None::<(u32, NoUpload, Option<f64>)>);
        for round in &self.rounds {
            let Some(Entry::Read(timed)) = round.log.timed(phase, row) else { continue };
            if round.void() {
                void = true;
                continue;
            }
            match Self::quiet_in(round, phase, row) {
                Some(quiet) => {
                    if least.is_none_or(|(_, least, _)| quiet.p95 < least.p95) {
                        least = Some((round.round, quiet, timed.budget));
                    }
                }
                None => few = true,
            }
        }
        match least {
            Some((round, quiet, budget)) => QuietCell::Round(round, quiet, budget),
            None if few => QuietCell::Few,
            None if void => QuietCell::Void,
            None => QuietCell::Unread,
        }
    }

    /// The diagnostic: each statistic's least over every round, void ones included and each on its own (B4's
    /// reading), with the metres of the least worst frame; `None` where no round read the row. No verdict reads it.
    fn least(&self, phase: &str, row: &str) -> Option<Timed> {
        let read: Vec<Timed> = self
            .rounds
            .iter()
            .filter_map(|round| match round.log.timed(phase, row)? {
                Entry::Read(timed) => Some(timed),
                Entry::NotExercised => None,
            })
            .collect();
        let first = read.first()?;
        let least = |pick: fn(&Timed) -> f64| read.iter().map(pick).fold(f64::INFINITY, f64::min);
        let worst = read.iter().min_by(|a, b| a.worst.total_cmp(&b.worst)).expect("a round");
        Some(Timed {
            p50: least(|t| t.p50),
            p95: least(|t| t.p95),
            p99: least(|t| t.p99),
            worst: worst.worst,
            walked: worst.walked,
            worst_tick: worst.worst_tick,
            budget: first.budget,
            proposed: first.proposed,
        })
    }

    fn counted(&self, phase: &str, row: &str) -> CountCell {
        let entries: Vec<(u32, Entry<Counted>)> = self
            .rounds
            .iter()
            .filter_map(|round| Some((round.round, round.log.counted(phase, row)?)))
            .collect();
        let read: Vec<(u32, Counted)> = entries
            .iter()
            .filter_map(|(round, entry)| match entry {
                Entry::Read(counted) => Some((*round, *counted)),
                Entry::NotExercised => None,
            })
            .collect();
        if entries.len() != self.rounds.len() {
            return CountCell::Missing;
        }
        match (read.first(), entries.is_empty()) {
            (None, true) => CountCell::Missing,
            (None, false) => CountCell::NotExercised,
            (Some(_), _) if read.len() != entries.len() => CountCell::Differs(read),
            (Some(&(_, first)), _) if read.iter().all(|(_, counted)| *counted == first) => {
                CountCell::Read(first)
            }
            (Some(_), _) => CountCell::Differs(read),
        }
    }

    /// Exactness applies even to rows outside the summary tables, including
    /// a row explicitly unexercised in one round but missing in another.
    fn check_counts(&self, out: &mut String, failures: &mut Vec<String>, run: &Run, tier: &Tier, arm: &str) {
        if !run.exact() || self.rounds.is_empty() {
            return;
        }
        let keys: BTreeSet<_> =
            self.rounds.iter().flat_map(|r| r.log.counted.iter().map(|(key, _)| key)).collect();
        for (phase, row) in keys {
            if crate::counts::REPORTED.iter().any(|(reported, _)| *reported == row) {
                continue;
            }
            let first = self.rounds[0].log.counted(phase, row);
            if self.rounds.iter().all(|r| r.log.counted(phase, row) == first) {
                continue;
            }
            let readings = self
                .rounds
                .iter()
                .map(|round| {
                    let value = match round.log.counted(phase, row) {
                        Some(Entry::Read(c)) => {
                            format!("{}/{}/{}", c.p50, c.p95, c.worst)
                        }
                        Some(Entry::NotExercised) => "not exercised".into(),
                        None => "missing".into(),
                    };
                    format!("r{} {value}", round.round)
                })
                .collect::<Vec<_>>()
                .join(", ");
            let unit = if arm.is_empty() { run.name.clone() } else { format!("{} {arm}", run.name) };
            let why = format!(
                "{unit} on {}: the count {row:?} differs between rounds ({phase}: {readings})",
                tier.name
            );
            let _ = writeln!(out, "- **Fail:** {why}");
            failures.push(why);
        }
    }

    /// The least of the valid rounds' readings of a plain bench's field; `Err` where every round that read it is
    /// void, `None` where none did.
    fn field(&self, name: &str) -> Option<Result<f64, ()>> {
        let of = |log: &Log| {
            let streamer = log.streaming_cpu.as_ref().and_then(|fields| fields.get(name));
            log.fields.get(name).or(streamer).copied()
        };
        let read = || self.rounds.iter().filter_map(|round| Some((round, of(&round.log)?)));
        read().next()?;
        let valid = read().filter(|(round, _)| round.valid(phase_of_field(name)));
        Some(valid.map(|(_, value)| value).reduce(f64::min).ok_or(()))
    }
}

/// The phase a plain bench's field is timed in: its `gpu_` fields the GPU's.
fn phase_of_field(name: &str) -> &'static str {
    if name.starts_with("gpu_") { "gpu" } else { "cpu" }
}

/// The report, and what in it fails: counts that should be exact and moved between rounds, phases of a running
/// day that started at different hours, and units that failed.
pub fn report(inputs: &Inputs<'_>) -> (String, Vec<String>) {
    let manifest = inputs.manifest;
    let mut out = String::new();
    let mut failures = Vec::new();
    let _ = writeln!(out, "# {}: {}\n", manifest.title(), inputs.commit);
    let preparation =
        super::preparation::verify(manifest, inputs.logs, inputs.smoke.then_some(super::manifest::SMOKE));
    let preset = match preparation {
        Ok(preset) => preset.unwrap_or_else(|| manifest.preset.clone()),
        Err(error) => {
            let _ = writeln!(out, "**Unverified inputs. Diagnostic report only.** {error}\n");
            failures.push(error);
            "unverified".into()
        }
    };
    if inputs.smoke {
        smoke::report(
            &mut out,
            &mut failures,
            manifest,
            inputs.logs,
            &manifest.every_unit(Some(super::manifest::SMOKE)),
            &preset,
        );
        return (out, failures);
    }
    let units: Vec<Unit> = manifest.every_unit(None);
    let before = failures.len();
    let (statuses, devices) = checked_units(inputs.logs, &units, &mut failures);
    for why in &failures[before..] {
        let _ = writeln!(out, "**Fail:** {why}");
    }
    let done = statuses.values().filter(|status| status.as_ref().is_some_and(Status::complete)).count();

    let _ = writeln!(
        out,
        "The `{}` district, {} round(s) of each run. A time is one round's own, named: the round a verdict \
         reads, the least p95 of every round on the CPU and of the valid rounds on the GPU, where a round the \
         display's lock voids is left out; a round a busy machine voids is left out of both; where each statistic's least over every round, void ones too, \
         differs from it, that is shown beside as a diagnostic, judged on nothing, since no round need have read \
         it. Each timed run's rounds table gives every round's lock beside its floor and its chance with no \
         lock. A counting run reads the same counts in every round; a timed walk's counts follow what streaming \
         landed when, so they can differ between rounds, each round's shown and a round over its budget marked. \
         {done} of {} units complete. **This is a Mac:** none of spec §3.1's devices; every figure \
         is this machine at a tier's settings, size and cook, and each phone figure is still owed to a phone. On \
         Metal passes overlap, unless a run submits each alone (`--serial-passes`, its log says which): there of \
         the GPU rows only the frame is exact, a pass's figure is what it added, and the verdicts judge the \
         prepasses and shadows as one depth-only row and a pass on the frames with no upload in flight (the exit \
         run's rules), a GPU table printing a pass row's figure on those frames, from the round its verdict \
         reads, beside its every frame. Where they don't overlap, every GPU row is judged on every frame, the \
         prepasses and shadows apart. The display's 60 Hz lock voids a round either way. A sitting's first unit that \
         started above a load of {}, or a unit that started after another of its sitting or ended above its tier \
         and kind's limit (`load-limits.ron`), is void, on the CPU too, and its run says so. Times in ms: p50 / p95 / worst @ metres along the walk, the \
         budget in brackets; **bold is over** its budget, and the last column says by how much. A verdict reads \
         a p95 alone, so a bold p50 or worst frame is over its budget without failing anything; a figure no \
         verdict reads is unmarked, in a run's column and its baseline's: a pass row's every-frame figure where \
         passes overlap, and `gpu depth only` where they don't. §3.4's draw budget is on the main view's draw calls after culling (a run of equal draws is one call), as \
         m5-plan §3 decided: `main draws`; `draw calls` is every call the frame submitted, every pass's, \
         beside it with no budget.\n",
        preset,
        manifest.rounds,
        units.len(),
        manifest.load_bound
    );
    match LoadLimits::read(inputs.logs) {
        Some(limits) => {
            let each: Vec<String> = limits.limits.iter().map(limits::Limit::describe).collect();
            // A limit whose sitting ended over what a build reads may have come from a busy machine (after M6
            // Z3's review): it would pass the busy rounds it is meant to void.
            for limit in limits.limits.iter().filter(|limit| limit.suspect(manifest)) {
                let why = format!(
                    "load limit {} is suspect: its highest end is over {}, what a build reads; move sitting {} to \
                     void/, run it again and calibrate again",
                    limit.describe(),
                    manifest.load_limit_ceiling,
                    limit.sitting
                );
                let _ = writeln!(out, "**Fail:** {why}.\n");
                failures.push(why);
            }
            let _ = writeln!(
                out,
                "**Load limits** (`{}`, from the calibrating sittings): {}.\n",
                limits::FILE,
                each.join(", ")
            );
        }
        None => {
            let _ = writeln!(
                out,
                "**Not calibrated:** no `{}` in the batch's folder, so every start is held to {} and an end over \
                 it is only said: run `cargo xtask bench-scale calibrate` once each tier and kind's first sitting \
                 has run.\n",
                limits::FILE,
                manifest.load_bound
            );
        }
    }
    for why in void_twice_by_its_end(inputs, &units, &statuses) {
        let _ = writeln!(out, "**Fail:** {why}.\n");
        failures.push(why);
    }
    if inputs.baseline.is_some() {
        let _ = writeln!(
            out,
            "**The baseline drew the phones at their scenes' size:** B4 walked Mobile-High at 1600x740 and \
             Mobile-Low at 1280x590, with nothing upscaled, where this batch draws each phone tier onto its panel \
             (the manifest's size), its scene capped and upscaled. A phone row's baseline column isn't the same \
             frame: it leaves out the upscale and the interface at the panel's size, and its levels and size \
             culling read fewer rows.\n"
        );
    }
    // Units with no status yet, by run (a batch part-way has hundreds); a unit that ran and failed by name.
    let mut not_run: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let exit_seven = manifest.runs.iter().any(|run| run.serves.contains(&7));
    for unit in &units {
        let run = &manifest.runs[unit.run];
        let entry = not_run.entry(run.name.as_str()).or_default();
        let status = &statuses[unit.name.as_str()];
        if status.is_none()
            && unit.device.is_none()
            && !run.timed
            && run.read.contains(&Read::Pipelines)
            && exit_seven
        {
            let why = format!("{}: missing exit test 7 counting unit", unit.name);
            let _ = writeln!(out, "- **Fail:** {why}");
            failures.push(why);
        }
        entry.1 += 1;
        if status.is_none() {
            entry.0 += 1;
        }
    }
    let not_run: Vec<String> = not_run
        .into_iter()
        .filter(|(_, (missing, _))| *missing > 0)
        .map(|(run, (missing, all))| format!("{run} ({missing} of {all})"))
        .collect();
    if !not_run.is_empty() {
        let _ = writeln!(out, "**Not run yet**, units by run: {}.\n", not_run.join(", "));
    }
    let failed: Vec<String> = statuses
        .iter()
        .filter_map(|(name, status)| Some((name, status.as_ref()?)))
        .filter(|(_, status)| !status.complete())
        .map(|(name, status)| format!("{name}: {}", status.describe()))
        .collect();
    if !failed.is_empty() {
        let _ = writeln!(out, "**Failed:**\n");
        for failure in &failed {
            let _ = writeln!(out, "- {failure}");
        }
        let _ = writeln!(out);
        failures.extend(failed);
    }
    // A manifest of probes (M6 B9) serves no exit test: it says which packages each run settles instead.
    if manifest.runs.iter().any(|run| !run.serves.is_empty()) {
        verdict::section(&mut out, &mut failures, inputs, &units, &statuses, &devices);
    }
    if let Some(reference) = inputs.reference {
        translated::section(&mut out, &mut failures, inputs, reference, &units, &statuses);
    }
    packages_section(&mut out, manifest);
    if !manifest.gaps.is_empty() {
        let _ = writeln!(out, "**What this batch can't measure yet:**\n");
        for gap in &manifest.gaps {
            let _ = writeln!(out, "- {gap}");
        }
        let _ = writeln!(out);
    }

    // Whether any run found a round to stand beside, once one looked for it.
    let mut stood = None;
    for (tier_index, tier) in manifest.tiers.iter().enumerate() {
        let _ = writeln!(out, "## {}\n", title(&tier.name));
        for (run_index, run) in manifest.runs.iter().enumerate() {
            if !run.on(&tier.name) || !run.variants.is_empty() || !run.devices.is_empty() {
                continue;
            }
            let mut rounds = gather(inputs, &units, &statuses, run_index, tier_index, None);
            read_traces(&mut rounds, inputs.logs, run, tier, None);
            let before = failures.len();
            let beside = run.beside.as_deref().and_then(|name| baseline(inputs, name, tier, &mut failures));
            for why in &failures[before..] {
                let _ = writeln!(out, "**Fail:** {why}\n");
            }
            if run.beside.is_some() {
                *stood.get_or_insert(false) |= beside.is_some();
            }
            section(&mut out, &mut failures, manifest, run, tier, &rounds, beside.as_ref());
        }
    }

    if let Some(folder) = inputs.baseline
        && stood == Some(false)
    {
        let why = match std::fs::read_dir(folder) {
            Ok(_) => format!("the baseline {} holds no round these runs stand beside", folder.display()),
            Err(error) => format!("cannot read the baseline {}: {error}", folder.display()),
        };
        let _ = writeln!(out, "**Fail:** {why}\n");
        failures.push(why);
    }

    let pairs: Vec<(usize, &Run)> =
        manifest.runs.iter().enumerate().filter(|(_, run)| !run.variants.is_empty()).collect();
    if !pairs.is_empty() {
        let _ = writeln!(out, "## Pairs\n");
        let _ = writeln!(
            out,
            "Each pair's variants alternated inside one sitting a round, the order turned each round. A time is the \
             round a verdict reads (p50 / p95, the round named), the GPU's from the valid rounds; a plain bench's \
             field the least of the valid rounds; counts p50 / worst. Two arms' cells can come from two rounds, \
             so no cell less another is a cost: the differences under each table are, each arm less the base \
             arm in the same round, over the rounds valid in both, their median beside the base arm's own spread \
             from round to round, and *beyond the spread* or *within it*, and how far the differences themselves \
             spread, which says how steady the cost is. Beside a GPU pass row, \
             its frames with no upload in flight (no new asset's bytes and no raised texture level from two frames \
             before to one after; a frame's own buffer writes are still in), from the valid round with the least \
             p95 there, a diagnostic: an upload lands in whichever passes are drawing, so arms that upload \
             differently can differ by it. \
             Each variant's rounds and their locks follow its table.\n"
        );
    }
    for (run_index, run) in pairs {
        let _ = writeln!(out, "### {}: {}\n", run.name, run.about);
        settles_note(&mut out, run);
        if let Some(size) = &run.size {
            let _ = writeln!(out, "At {size}, its package's own size, not the tier's.\n");
        }
        let names: Vec<&str> = run.variants.iter().map(|variant| variant.name.as_str()).collect();
        let _ = writeln!(out, "| Tier | Row | {} |", names.join(" | "));
        let _ = writeln!(out, "|---|---|{}", "---|".repeat(names.len()));
        // The loads after the table, which a line between its rows would break.
        let mut notes = String::new();
        for (tier_index, tier) in manifest.tiers.iter().enumerate() {
            if !run.on(&tier.name) {
                continue;
            }
            let variants: Vec<Rounds> = (0..run.variants.len())
                .map(|variant| gather(inputs, &units, &statuses, run_index, tier_index, Some(variant)))
                .collect();
            let arms: Vec<(&str, &Rounds)> =
                run.variants.iter().map(|variant| variant.name.as_str()).zip(&variants).collect();
            let counted = companion(inputs, &units, &statuses, run, tier);
            let blind = not_seen(run, tier, &arms, counted.as_ref());
            seen_floors_note(&mut notes, run, tier, &arms, counted.as_ref());
            for row in &run.rows {
                // A time of frames the subject wasn't in prices nothing, so none is printed (M6 Z3).
                let priced = blind.is_empty()
                    || !variants.iter().flat_map(|arm| &arm.rounds).any(|round| timed_in(round, row));
                let cell = |rounds| if priced { pair_cell(rounds, row) } else { "**not seen**".to_owned() };
                let cells: Vec<String> = variants.iter().map(cell).collect();
                let _ = writeln!(out, "| {} | {row} | {} |", title(&tier.name), cells.join(" | "));
            }
            if blind.is_empty() {
                let share = share_of(run, tier, &variants, counted.as_ref());
                differences_table(&mut notes, run, tier, &variants, share);
            } else {
                not_seen_note(&mut notes, &mut failures, run, tier, &blind);
            }
            if run.read.contains(&Read::Cpu) {
                let tails: Vec<Option<String>> = variants.iter().map(tails_cell).collect();
                if tails.iter().any(Option::is_some) {
                    let cells: Vec<String> =
                        tails.into_iter().map(|cell| cell.unwrap_or_else(|| "not read".to_owned())).collect();
                    let _ = writeln!(out, "| {} | {TAILS_ROW} | {} |", title(&tier.name), cells.join(" | "));
                }
            }
            for (variant, rounds) in run.variants.iter().zip(&variants) {
                let what = format!("{} {}", title(&tier.name), variant.name);
                load_note(&mut notes, manifest, rounds, &what);
                exercised_note(&mut notes, &mut failures, run, tier, rounds, &variant.name);
                stood_note(&mut notes, &mut failures, run, tier, rounds, &variant.name);
                locks_note(&mut notes, rounds, &what);
                if !rounds.rounds.is_empty() && run.day_on(&tier.name, Some(variant)) {
                    day_check(&mut notes, &mut failures, run, tier, rounds, &format!("{what}: "));
                }
                rounds.check_counts(&mut notes, &mut failures, run, tier, &variant.name);
                if run.read.contains(&Read::Pipelines) && !rounds.rounds.is_empty() {
                    pipelines(&mut notes, &mut failures, run, tier, rounds, &variant.name);
                }
            }
        }
        let _ = writeln!(out);
        out.push_str(&notes);
    }

    // The devices' walks (M5 Z2), each tier's runs in a section of its own, as this Mac's are.
    for (device_index, device) in manifest.devices.iter().enumerate() {
        if !manifest.runs.iter().any(|run| run.devices.contains(&device.name)) {
            continue;
        }
        for (tier_index, tier) in manifest.tiers.iter().enumerate() {
            let walks: Vec<(usize, &Run)> = manifest
                .runs
                .iter()
                .enumerate()
                .filter(|(_, run)| run.devices.contains(&device.name) && run.on(&tier.name))
                .collect();
            if walks.is_empty() {
                continue;
            }
            let _ = writeln!(out, "## {}, {}\n", capital(&device.about), title(&tier.name));
            let _ = writeln!(out, "{}\n", device_note(device));
            for (run_index, run) in walks {
                let rounds = &devices[&(device_index, run_index, tier_index)];
                section(&mut out, &mut failures, manifest, run, tier, rounds, None);
            }
        }
    }
    (out, failures)
}

/// What a device's walk is and isn't: what its section and its verdict lines say.
fn device_note(device: &Device) -> String {
    format!(
        "`cargo xtask bench-scale device --platform {}`: the `{}` district's phone tree in the bundle beside the \
         shipped mobile cook, walked by counts. **Counts only:** no time read on {} is judged, and none is a \
         phone's.",
        device.name, device.preset, device.about
    )
}

/// Each verdict of the units that walked on device `device` (by its index) in `logs`, a line each, and a line
/// for each that failed (M5 Z2): what `bench-scale device` prints when its walks are done.
pub fn device_verdicts(manifest: &ScaleBench, logs: &Path, device: usize) -> (Vec<String>, Vec<String>) {
    let units = manifest.on_device(device, &[], None);
    let mut lines = vec![device_note(&manifest.devices[device])];
    let mut failures = Vec::new();
    let (_, devices) = checked_units(logs, &units, &mut failures);
    for row in verdict::device_rows(manifest, &devices, device) {
        lines.push(format!("exit test {} on {}: {}{}", row.test, row.tier, row.verdict, row.why_suffix()));
        if row.failed {
            failures.push(format!("exit test {} on {}: {}", row.test, row.tier, row.why.join("; ")));
        }
    }
    (lines, failures)
}

/// The packages the runs settle (M6 B9), each with its runs, whose rounds spec §3.9 reads for its go or kill.
/// Nothing where no run names one.
fn packages_section(out: &mut String, manifest: &ScaleBench) {
    let packages = manifest.packages();
    if packages.is_empty() {
        return;
    }
    let _ = writeln!(out, "## What each run settles\n");
    let _ = writeln!(
        out,
        "The packages of docs/m6-plan.md whose \"Measure first\" or \"Kill if\" reads a run here, each with its \
         runs. The go or kill is the package's row's, read from the runs' valid rounds into spec §3.9.\n"
    );
    let _ = writeln!(out, "| Package | Runs |");
    let _ = writeln!(out, "|---|---|");
    for (package, runs) in packages {
        let runs: Vec<String> = runs.iter().map(|run| format!("`{run}`")).collect();
        let _ = writeln!(out, "| {package} | {} |", runs.join(", "));
    }
    let _ = writeln!(out);
}

/// The packages a run settles, under its heading.
fn settles_note(out: &mut String, run: &Run) {
    if !run.settles.is_empty() {
        let _ = writeln!(out, "Settles {}.\n", run.settles.join(", "));
    }
}

/// A run's section on one tier: a table for each thing it's read for.
fn section(
    out: &mut String,
    failures: &mut Vec<String>,
    manifest: &ScaleBench,
    run: &Run,
    tier: &Tier,
    rounds: &Rounds,
    beside: Option<&Rounds>,
) {
    let _ = writeln!(out, "### {}: {}\n", run.name, run.about);
    settles_note(out, run);
    if let Some(stands_in) = &run.stands_in {
        let tests: Vec<String> = run.serves.iter().map(u32::to_string).collect();
        let _ = writeln!(
            out,
            "**A stand-in, not measured as written:** {stands_in}. Exit test{} {} {} these rows as not measured, \
             never as a pass.\n",
            if tests.len() > 1 { "s" } else { "" },
            tests.join(" and "),
            if tests.len() > 1 { "read" } else { "reads" }
        );
    }
    if rounds.rounds.is_empty() {
        let _ = writeln!(out, "Not run.\n");
        return;
    }
    load_note(out, manifest, rounds, "");
    exercised_note(out, failures, run, tier, rounds, "");
    stood_note(out, failures, run, tier, rounds, "");
    if run.timed {
        rounds_table(out, rounds);
    }
    let beside_name = run.beside.as_deref().unwrap_or("baseline");
    rounds.check_counts(out, failures, run, tier, "");
    bursts::diagnostics(out, rounds);
    let blind = not_seen(run, tier, &[("", rounds)], None);
    seen_floors_note(out, run, tier, &[("", rounds)], None);
    if !blind.is_empty() {
        not_seen_note(out, failures, run, tier, &blind);
    }
    for read in &run.read {
        match read {
            // Times of frames the subject wasn't in price nothing (M6 Z3).
            Read::Cpu | Read::Gpu | Read::Cast if !blind.is_empty() => {}
            Read::Cpu => {
                // The spans' own rows read in their table; the CPU frame stays in this one too, as the verdicts' row.
                timed_table(out, rounds, beside, beside_name, "cpu", |row| {
                    !row.starts_with("gpu ") && !row.ends_with(" on core") && row != "record"
                });
                spans_table(out, rounds);
                excluded_table(out, rounds);
            }
            Read::Gpu => {
                timed_table(out, rounds, beside, beside_name, "gpu", |row| row.starts_with("gpu "));
                copies_note(out, rounds);
                overlap_table(out, rounds);
                // A run that reads no CPU rows prints its left-out frames here (fixed after the backfill fix's
                // review): a `[Gpu]` pair's untimed and incomplete frames are said too.
                if !run.read.contains(&Read::Cpu) {
                    excluded_table(out, rounds);
                }
            }
            Read::Counts => {
                let budgeted = budgeted_counts(rounds);
                let phase = phase_of_counts(rounds);
                let rows: Vec<&str> = budgeted
                    .iter()
                    .map(String::as_str)
                    .chain(COUNTS.into_iter().filter(|row| !budgeted.iter().any(|b| b == row)))
                    .chain(EFFECT_COUNTS.into_iter().filter(|row| {
                        matches!(rounds.counted(phase, row), CountCell::Read(_) | CountCell::Differs(_))
                    }))
                    .collect();
                count_table(out, rounds, beside, beside_name, &rows);
            }
            Read::Streaming => {
                streaming_table(out, run, tier, rounds, beside, beside_name);
                streaming_notes(out, rounds);
            }
            Read::Cast => {
                let _ = writeln!(out, "Characters (exit test 5):\n");
                let _ = writeln!(out, "| Row | Read | Over |");
                let _ = writeln!(out, "|---|---|---|");
                for row in CAST_TIMED {
                    let phase = if row.starts_with("gpu ") { "gpu" } else { "cpu" };
                    let (cell, quiet, over) = judged_cells(rounds, phase, row);
                    let cell = quiet.map_or_else(
                        || cell.clone(),
                        |quiet| format!("{cell}; the verdict reads, no upload in flight: {quiet}"),
                    );
                    let _ = writeln!(out, "| {} | {cell} | {over} |", title(row));
                }
                count_rows(out, rounds, None, &CAST_COUNTED, false);
                let _ = writeln!(out);
            }
            Read::Memory => memory_table(out, tier, rounds, beside, beside_name),
            Read::Trips => trips(out, rounds),
            Read::Pipelines => pipelines(out, failures, run, tier, rounds, ""),
        }
    }
    if run.day_on(&tier.name, None) {
        day_check(out, failures, run, tier, rounds, "");
    }
}

/// The units voided twice by their end alone, a line each (after M6 Z3's review): the round in the folder and the
/// one moved to `void/` both started within their bound and ended over their kind's limit, so the limit is low for
/// the unit, not the machine busy, and running it again would loop. Each says to calibrate with it.
fn void_twice_by_its_end(
    inputs: &Inputs<'_>,
    units: &[Unit],
    statuses: &BTreeMap<&str, Option<Status>>,
) -> Vec<String> {
    let manifest = inputs.manifest;
    let Some(limits) = LoadLimits::read(inputs.logs) else { return Vec::new() };
    let mut said = Vec::new();
    for unit in units.iter().filter(|unit| {
        let run = &manifest.runs[unit.run];
        unit.device.is_none() && (run.timed || run.pace(&manifest.tiers[unit.tier].name).is_some())
    }) {
        if statuses.get(unit.name.as_str()).is_none_or(Option::is_none) {
            continue;
        }
        let limit = limits.limit(&manifest.tiers[unit.tier].name, manifest.runs[unit.run].kind());
        if let Ok((now, before)) = limits::voided_twice_by_its_end(manifest, limit, inputs.logs, &unit.name) {
            said.push(format!(
                "{} was voided twice by its end alone ({before:.1}, then {now:.1}, over its kind's limit of {:.1}, \
                 each start within its bound): the limit is low for it, not the machine busy; calibrate with it, \
                 `cargo xtask bench-scale calibrate --with {}`, rather than running it again",
                unit.name,
                limit.unwrap_or_default(),
                unit.name
            ));
        }
    }
    said
}

/// The rounds a busy machine voids, each with its load (M6 Z3).
fn load_note(out: &mut String, manifest: &ScaleBench, rounds: &Rounds, what: &str) {
    let busy: Vec<String> = rounds
        .rounds
        .iter()
        .filter_map(|round| Some(format!("r{} at {:.1}", round.round, round.busy?)))
        .collect();
    if !busy.is_empty() {
        let what = if what.is_empty() { String::new() } else { format!("{what}: ") };
        let _ = writeln!(
            out,
            "{what}**void, the machine busy:** {}, above the load of {} as a sitting's first round started, or its \
             kind's limit (`{}`) as a later one started or any ended; its times and paced waits count for nothing.\n",
            busy.join(", "),
            manifest.load_bound,
            limits::FILE
        );
    }
    let ended: Vec<String> = rounds
        .rounds
        .iter()
        .filter_map(|round| Some(format!("r{} at {:.1}", round.round, round.end_load?)))
        .collect();
    if !ended.is_empty() {
        let what = if what.is_empty() { String::new() } else { format!("{what}: ") };
        let _ = writeln!(
            out,
            "{what}ended over the start's load of {}: {}. No limit holds for its kind: run \
             `cargo xtask bench-scale calibrate` once each tier and kind's first sitting has run (`{}`); until \
             then this voids nothing.\n",
            manifest.load_bound,
            ended.join(", "),
            limits::FILE
        );
    }
}

/// The rows of [`Run::exercised`] that a round didn't read above nothing, each with its round (M6 Z3).
fn unexercised(run: &Run, rounds: &Rounds) -> Vec<String> {
    let phase = phase_of_counts(rounds);
    let mut missed = Vec::new();
    for row in &run.exercised {
        for round in &rounds.rounds {
            let timed = ["gpu", "cpu"]
                .iter()
                .any(|phase| matches!(round.log.timed(phase, row), Some(Entry::Read(_))));
            let counted = match round.log.counted(phase, row) {
                Some(Entry::Read(counted)) => counted.worst > 0,
                _ => false,
            };
            if !timed && !counted && round.log.fields.get(row).is_none_or(|value| *value <= 0.0) {
                missed.push(format!("{row:?} not exercised in r{}", round.round));
            }
        }
    }
    missed
}

/// How many of a hundred frames a walk may stand still in: its last steps onto the rail's end.
const STOOD_PERCENT: u64 = 1;

/// Says a walk stood still at its rail's end ([`Log::stood`](super::log::Log::stood)), and fails the run unless it
/// gives a reason ([`Run::stands`]): those frames all draw one view, so its median can be that view's (M6 Z3).
fn stood_note(
    out: &mut String,
    failures: &mut Vec<String>,
    run: &Run,
    tier: &Tier,
    rounds: &Rounds,
    arm: &str,
) {
    let phases = rounds.rounds.iter().flat_map(|round| &round.log.stood);
    let still = phases.filter(|(_, (stood, frames))| stood * 100 > frames * STOOD_PERCENT);
    let Some((phase, (stood, frames))) =
        still.max_by_key(|(_, (stood, frames))| stood * 1_000 / frames.max(&1))
    else {
        return;
    };
    let arm = if arm.is_empty() { String::new() } else { format!(" ({arm})") };
    let what = format!("its walk stood still in {stood} of {frames} frames ({phase})");
    if let Some(why) = &run.stands {
        let _ = writeln!(out, "{}{arm}: {what}, as meant: {why}.\n", title(&tier.name));
        return;
    }
    let _ = writeln!(out, "{}{arm}: **stood still:** {what}.\n", title(&tier.name));
    failures.push(format!("{}{arm} on {}: {what}", run.name, tier.name));
}

/// Fails a run whose named rows weren't exercised ([`Run::exercised`]), and says which.
fn exercised_note(
    out: &mut String,
    failures: &mut Vec<String>,
    run: &Run,
    tier: &Tier,
    rounds: &Rounds,
    arm: &str,
) {
    let missed = unexercised(run, rounds);
    if missed.is_empty() {
        return;
    }
    let judged = verdict::judges(run, arm);
    let arm = if arm.is_empty() { String::new() } else { format!(" ({arm})") };
    let _ =
        writeln!(out, "{}{arm}: **its subject didn't draw:** {}.\n", title(&tier.name), missed.join(", "));
    // A run an exit test's verdict reads fails there, once (`verdict::judge`); every other run fails here.
    if !judged {
        failures.push(format!("{}{arm} on {}: {}", run.name, tier.name, missed.join(", ")));
    }
}

/// The rounds of the counting run that counts for `run` on `tier` ([`Run::counted_by`]), with its name: on the tier
/// where it walks there, else on its own.
fn companion<'run>(
    inputs: &Inputs<'_>,
    units: &[Unit],
    statuses: &BTreeMap<&str, Option<Status>>,
    run: &'run Run,
    tier: &Tier,
) -> Option<(&'run str, Rounds)> {
    let name = run.counted_by.get(&tier.name)?;
    let manifest = inputs.manifest;
    let by = manifest.runs.iter().position(|other| other.name == *name)?;
    let on = |tier: &Tier| manifest.runs[by].on(&tier.name);
    let at = manifest
        .tiers
        .iter()
        .position(|other| other.name == tier.name && on(other))
        .or_else(|| manifest.tiers.iter().position(on))?;
    Some((name, gather(inputs, units, statuses, by, at, None)))
}

/// What a round counted of `row`, at `at`; 0 where nothing exercised it.
fn counted_at(round: &Round, phase: &str, row: &str, at: SeenAt) -> u64 {
    match round.log.counted(phase, row) {
        Some(Entry::Read(counted)) => match at {
            SeenAt::P50 => counted.p50,
            SeenAt::P95 => counted.p95,
            SeenAt::Worst => counted.worst,
        },
        _ => 0,
    }
}

/// The rounds a `seen` row is read on: the counting run's for a row only it counts, else the arms it names.
fn seen_by<'a>(
    seen: &Seen,
    arms: &[(&'a str, &'a Rounds)],
    companion: Option<&'a (&'a str, Rounds)>,
) -> Vec<(&'a str, &'a Rounds)> {
    if seen.counted {
        companion.iter().map(|(name, rounds)| (*name, rounds)).collect()
    } else {
        arms.iter()
            .filter(|(arm, _)| seen.arm.as_deref().is_none_or(|named| named == *arm))
            .copied()
            .collect()
    }
}

/// A `seen` row's floor for one arm on `tier` (M6 Z3): the larger of the manifest's least, counted on the `ci`
/// preset, and half the most any of that arm's own rounds counted (the bench's preset, `budget`, is denser), so a
/// round that saw a quarter of what the same arm saw in another round fails; with the arm's most where that is the
/// larger. Never across arms: a pair's arms can differ by design (one menu against three), and the busier arm's
/// count says nothing of what the other must draw.
fn seen_floor(seen: &Seen, tier: &Tier, rounds: &Rounds) -> (u64, Option<u64>) {
    let least = seen.least_on(&tier.name);
    let phase = phase_of_counts(rounds);
    let most =
        rounds.rounds.iter().map(|round| counted_at(round, phase, &seen.row, seen.at)).max().unwrap_or(0);
    if most / 2 > least { (most / 2, Some(most)) } else { (least, None) }
}

/// Each `seen` row's floor on `tier` and where it came from, one line (M6 Z3).
fn seen_floors_note(
    out: &mut String,
    run: &Run,
    tier: &Tier,
    arms: &[(&str, &Rounds)],
    companion: Option<&(&str, Rounds)>,
) {
    let judges = || run.seen.iter().filter(|seen| seen.judges(&tier.name));
    if judges().next().is_none() || arms.iter().all(|(_, rounds)| rounds.rounds.is_empty()) {
        return;
    }
    let floor = |seen: &Seen, rounds: &Rounds| {
        let (floor, most) = seen_floor(seen, tier, rounds);
        let from = most.map_or_else(
            || "the manifest's".to_owned(),
            |most| format!("half the arm's {}", thousands(most)),
        );
        format!("{} ({from})", thousands(floor))
    };
    let floors: Vec<String> = judges()
        .map(|seen| {
            let read_by = seen_by(seen, arms, companion);
            let each: Vec<String> = match read_by.as_slice() {
                [(_, rounds)] => vec![floor(seen, rounds)],
                read_by => {
                    read_by.iter().map(|(who, rounds)| format!("{who} {}", floor(seen, rounds))).collect()
                }
            };
            format!("`{}` at {} ≥ {}", seen.row, seen.at.name(), each.join(", "))
        })
        .collect();
    let _ = writeln!(out, "{}: seen floors: {}.\n", title(&tier.name), floors.join("; "));
}

/// What a run's `seen` didn't reach on `tier`, a line each, over the arms (by name) that have a round, or over the
/// counting run's rounds for a row only it counts (M6 Z3): every round must reach its own arm's floor
/// ([`seen_floor`]). A `seen` that doesn't judge `tier` ([`Seen::tiers`]) reads nothing there.
fn not_seen(
    run: &Run,
    tier: &Tier,
    arms: &[(&str, &Rounds)],
    companion: Option<&(&str, Rounds)>,
) -> Vec<String> {
    let mut short = Vec::new();
    if arms.iter().all(|(_, rounds)| rounds.rounds.is_empty()) {
        return short;
    }
    for (_, rounds) in arms {
        for round in &rounds.rounds {
            short.extend(round.log.burst_errors.iter().map(|problem| format!("r{} {problem}", round.round)));
        }
    }
    for seen in run.seen.iter().filter(|seen| seen.judges(&tier.name)) {
        for (who, rounds) in seen_by(seen, arms, companion) {
            let (least, _) = seen_floor(seen, tier, rounds);
            if seen.counted && rounds.rounds.is_empty() {
                short.push(format!("`{who}`, which counts its `{}`, hasn't run", seen.row));
            }
            let phase = phase_of_counts(rounds);
            for round in &rounds.rounds {
                if let Some(row) = &seen.timing
                    && !(round.valid("gpu")
                        && matches!(round.log.timed("gpu", row), Some(Entry::Read(t)) if t.p95.is_finite() && t.p95 > 0.0))
                {
                    short.push(format!("{who} r{} lacks a valid `{row}` timing", round.round));
                }
                let read = counted_at(round, phase, &seen.row, seen.at);
                if read < least {
                    let who = if who.is_empty() { String::new() } else { format!("{who} ") };
                    short.push(format!(
                        "{who}r{} read {} of `{}` at {}, and {} say its subject drew",
                        round.round,
                        thousands(read),
                        seen.row,
                        seen.at.name(),
                        thousands(least)
                    ));
                }
            }
        }
    }
    short
}

/// A run's counted share on `tier` ([`Run::share`]), in percent, and the words that say where it came from: the least
/// any round counted. Nothing for a run without one, or where no round counted it.
fn share_of(
    run: &Run,
    tier: &Tier,
    variants: &[Rounds],
    companion: Option<&(&str, Rounds)>,
) -> Option<(f64, String)> {
    let share = run.share.as_ref()?;
    let (who, rounds) = match companion {
        Some((name, rounds)) => (*name, rounds),
        None => {
            let arm = (0..variants.len()).find(|arm| *arm != run.base_arm())?;
            (run.variants[arm].name.as_str(), &variants[arm])
        }
    };
    let phase = phase_of_counts(rounds);
    let counts = |round: &Round| {
        let part = counted_at(round, phase, &share.part, SeenAt::P50);
        let whole = match &share.whole {
            Some(row) => counted_at(round, phase, row, SeenAt::P50),
            None => share.cap.get(&tier.name).copied().unwrap_or(0),
        };
        (part > 0 && whole > 0).then_some((part, whole))
    };
    let (part, whole) = rounds
        .rounds
        .iter()
        .filter_map(counts)
        .min_by(|a, b| (u128::from(a.0) * u128::from(b.1)).cmp(&(u128::from(b.0) * u128::from(a.1))))?;
    let of = share.whole.as_ref().map_or_else(|| "its cap".to_owned(), |row| format!("`{row}`"));
    let from = format!("`{}` {} of {of} {}, `{who}`", share.part, thousands(part), thousands(whole));
    Some((part as f64 * 100.0 / whole as f64, from))
}

/// Says a run's subject wasn't seen, in place of its times, and fails it.
fn not_seen_note(out: &mut String, failures: &mut Vec<String>, run: &Run, tier: &Tier, short: &[String]) {
    let _ =
        writeln!(out, "{}: **not seen:** {}. No time here prices it.\n", title(&tier.name), short.join("; "));
    failures.push(format!("{} on {}: not seen: {}", run.name, tier.name, short.join("; ")));
}

/// What each arm of a pair adds to its base arm, row by row (M6 Z3): the arm less the base in the same round, over
/// the rounds valid in both, so no drift between rounds is in it; the median of those differences; and beside it the
/// base arm's own spread over its valid rounds, which says whether the difference is one a round could have drawn by
/// itself. Nothing for a row no arm timed.
fn differences_table(
    out: &mut String,
    run: &Run,
    tier: &Tier,
    variants: &[Rounds],
    counted: Option<(f64, String)>,
) {
    let base = run.base_arm();
    let scale = run
        .share
        .as_ref()
        .zip(counted)
        .map(|(share, (percent, from))| (share, percent, from, share.row / percent));
    let factor = scale.as_ref().map(|(.., factor)| *factor);
    let mut lines = Vec::new();
    for row in &run.rows {
        if !variants.iter().flat_map(|arm| &arm.rounds).any(|round| timed_in(round, row)) {
            continue;
        }
        for (arm, rounds) in variants.iter().enumerate().filter(|(arm, _)| *arm != base) {
            let names = format!("{} − {}", run.variants[arm].name, run.variants[base].name);
            let difference = Difference::of(rounds, &variants[base], row);
            let scaled =
                factor.map_or_else(String::new, |factor| format!(" {} |", difference.scaled(factor)));
            lines.push(format!("| {row} | {names} | {} |{scaled}", difference.cells()));
        }
    }
    if lines.is_empty() {
        return;
    }
    let _ = writeln!(out, "{}, round by round:\n", title(&tier.name));
    if run.share.is_some() && scale.is_none() {
        let _ = writeln!(out, "**Raw alone:** no round counted the share its budget's row is for.\n");
    }
    match scale {
        Some((share, percent, from, factor)) => {
            let _ = writeln!(
                out,
                "{}: {percent:.1}% at the median, by count ({from}), where its budget's row is for {}%. Beside each raw \
                 difference, the same scaled by {factor:.2}.\n",
                capital(&share.of),
                trim(share.row)
            );
            let _ = writeln!(
                out,
                "| Row | Arms | Rounds valid in both | p50 | p95 | Scaled to {}% (p50 / p95) |",
                trim(share.row)
            );
            let _ = writeln!(out, "|---|---|---|---|---|---|");
        }
        None => {
            let _ = writeln!(out, "| Row | Arms | Rounds valid in both | p50 | p95 |");
            let _ = writeln!(out, "|---|---|---|---|---|");
        }
    }
    for line in lines {
        let _ = writeln!(out, "{line}");
    }
    let _ = writeln!(out);
}

/// Whether the round timed the row, void or not.
fn timed_in(round: &Round, row: &str) -> bool {
    ["gpu", "cpu"].iter().any(|phase| matches!(round.log.timed(phase, row), Some(Entry::Read(_))))
        || row.contains("_us") && round.log.fields.contains_key(row)
}

/// An arm less its base arm on one row.
struct Difference {
    /// The rounds valid in both arms.
    rounds: Vec<u32>,
    /// The median of the rounds' differences and the base arm's spread over its valid rounds, in µs, at p50 and at
    /// p95; no spread where fewer than two of them are valid. Where the base arm doesn't run the row at all, its
    /// figure is nothing in every round, so the spread is the arm's own.
    at: [(f64, Option<f64>); 2],
    /// How far the rounds' differences themselves spread at p50 and at p95, in µs: how steady the cost is, beside
    /// the base arm's drift. None with fewer than two.
    steady: [Option<f64>; 2],
}

impl Difference {
    fn of(arm: &Rounds, base: &Rounds, row: &str) -> Self {
        let read = |rounds: &Rounds| -> BTreeMap<u32, (f64, f64)> {
            rounds.rounds.iter().filter_map(|round| Some((round.round, round.pair_figure(row)?))).collect()
        };
        let (arm, base) = (read(arm), read(base));
        let both: Vec<u32> = arm.keys().filter(|round| base.contains_key(round)).copied().collect();
        let differences = |pick: fn(&(f64, f64)) -> f64| -> Vec<f64> {
            both.iter().map(|round| pick(&arm[round]) - pick(&base[round])).collect()
        };
        let at = |pick: fn(&(f64, f64)) -> f64| {
            let mut values: Vec<f64> = base.values().map(pick).collect();
            if values.iter().all(|value| *value == 0.0) {
                values = arm.values().map(pick).collect();
            }
            (median(differences(pick)), spread(&values))
        };
        let steady = [spread(&differences(|read| read.0)), spread(&differences(|read| read.1))];
        Self { at: [at(|read| read.0), at(|read| read.1)], steady, rounds: both }
    }

    /// "+0.120 / −0.030": the medians times `factor`.
    fn scaled(&self, factor: f64) -> String {
        if self.rounds.is_empty() {
            return "not judged".to_owned();
        }
        let at = self.at.map(|(difference, _)| signed(difference * factor));
        format!("{} / {}", at[0], at[1])
    }

    /// "r1, r2 | +0.040, beyond the spread (0.012), the differences within 0.004 | −0.010, within the spread
    /// (0.050), the differences within 0.020".
    fn cells(&self) -> String {
        if self.rounds.is_empty() {
            return "**none:** no round is valid in both arms | not judged | not judged".to_owned();
        }
        let rounds: Vec<String> = self.rounds.iter().map(|round| format!("r{round}")).collect();
        let each = self.at.iter().zip(self.steady).map(|(&(difference, spread), steady)| {
            let steady =
                steady.map_or_else(String::new, |steady| format!(", the differences within {}", ms(steady)));
            let said = match spread {
                Some(spread) if difference.abs() > spread => {
                    format!("**beyond the spread** ({})", ms(spread))
                }
                Some(spread) => format!("within the spread ({})", ms(spread)),
                None => "one valid round: no spread to read it against".to_owned(),
            };
            format!("{}, {said}{steady}", signed(difference))
        });
        let each: Vec<String> = each.collect();
        format!("{} | {} | {}", rounds.join(", "), each[0], each[1])
    }
}

/// A difference in µs as ms with its sign.
fn signed(micros: f64) -> String {
    format!("{}{}", if micros < 0.0 { "−" } else { "+" }, ms(micros.abs()))
}

/// The middle value, the mean of the two middle ones of an even number; 0 of none.
fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    match values.len() {
        0 => 0.0,
        n if n % 2 == 1 => values[n / 2],
        n => f64::midpoint(values[n / 2 - 1], values[n / 2]),
    }
}

/// The most less the least of two values or more.
fn spread(values: &[f64]) -> Option<f64> {
    let least = values.iter().copied().reduce(f64::min)?;
    let most = values.iter().copied().reduce(f64::max)?;
    (values.len() >= 2).then_some(most - least)
}

/// A pair variant's rounds on one line (M6 B1), each with its lock beside its floor and its chance with no lock,
/// a void one marked; nothing where no round logged a GPU reading.
fn locks_note(out: &mut String, rounds: &Rounds, what: &str) {
    if !rounds.rounds.iter().any(|round| round.log.gpu_reading.is_some()) {
        return;
    }
    let each: Vec<String> = rounds
        .rounds
        .iter()
        .map(|round| {
            let void = if round.void() { " **void**" } else { "" };
            if let Some(load) = round.busy {
                return format!("r{}{void} by a load of {load:.1}", round.round);
            }
            match (round.lock(), &round.log.gpu_reading) {
                (Some(lock), _) => format!("r{}{void} lock {}", round.round, lock.describe()),
                (None, Some(reading)) => {
                    format!("r{} lock not read ({} slow frames, too few)", round.round, reading.slow_frames)
                }
                (None, None) => format!("r{} lock not logged", round.round),
            }
        })
        .collect();
    let _ = writeln!(out, "{what}'s rounds: {}.\n", each.join("; "));
}

/// Count rows that came with a budget, in the order the bench logged them, from the phase the table reads (a
/// counting walk's `drawn` as a measured walk's `cpu`).
fn budgeted_counts(rounds: &Rounds) -> Vec<String> {
    let read = phase_of_counts(rounds);
    let mut seen = BTreeSet::new();
    rounds
        .rounds
        .iter()
        .flat_map(|round| &round.log.counted)
        .filter(|((phase, _), entry)| {
            phase == read && matches!(entry, Entry::Read(counted) if counted.budget.is_some())
        })
        .filter(|((_, row), _)| seen.insert(row))
        .map(|((_, row), _)| row.clone())
        .collect()
}

fn timed_table(
    out: &mut String,
    rounds: &Rounds,
    beside: Option<&Rounds>,
    beside_name: &str,
    phase: &str,
    keep: impl Fn(&str) -> bool,
) {
    let rows: Vec<&str> =
        rounds.timed_keys().filter(|(p, row)| p == phase && keep(row)).map(|(_, row)| row.as_str()).collect();
    let _ = writeln!(out, "{} rows ({} phase):\n", if phase == "gpu" { "GPU" } else { "CPU" }, phase);
    if rows.is_empty() {
        let _ = writeln!(out, "missing: the log has no {phase} rows.\n");
        return;
    }
    // Where the backend overlaps its passes, a column for the figure each pass row's verdict reads.
    let quiet = phase == "gpu" && rounds.overlaps();
    if quiet {
        let _ = writeln!(
            out,
            "The backend overlaps its passes, so a pass row's verdict reads its frames with no upload in flight: \
             the least p95 of the valid rounds with a tenth of their timed frames free of uploads, its round's p50 \
             / p95 beside its every-frame figure, which no verdict reads. The prepasses and the shadows are judged \
             as one, `gpu depth only`.\n"
        );
        let _ = writeln!(
            out,
            "| Row | Read | The verdict reads: no upload in flight | {beside_name} | Over | The least of every \
             round (diagnostic) |"
        );
        let _ = writeln!(out, "|---|---|---|---|---|---|");
    } else {
        let _ =
            writeln!(out, "| Row | Read | {beside_name} | Over | The least of every round (diagnostic) |");
        let _ = writeln!(out, "|---|---|---|---|---|");
    }
    for row in rows {
        let judged = rounds.judged(phase, row);
        let (cell, judged_quiet, over) = judged_cells(rounds, phase, row);
        let cell =
            judged_quiet.map_or_else(|| cell.clone(), |judged_quiet| format!("{cell} | {judged_quiet}"));
        // The baseline's figure is marked as its own run's table would mark it (B1's fix review).
        let base = beside.map_or_else(
            || "none".to_owned(),
            |beside| {
                let cell = beside.judged(phase, row);
                if every_frame_judged(beside, phase, row) {
                    timed_text(&cell).0
                } else {
                    unmarked_text(&cell)
                }
            },
        );
        // Shown only where it reads differently from the judged round, to the places printed.
        let diagnostic = rounds.least(phase, row).map_or_else(String::new, |least| {
            let text = figures(&least, false);
            match &judged {
                TimedCell::Round(_, timed) if figures(timed, false) == text => String::new(),
                _ => text,
            }
        });
        let _ = writeln!(out, "| {} | {cell} | {base} | {over} | {diagnostic} |", title(row));
    }
    let _ = writeln!(out);
}

/// Work and waits (M6 B3): each span's wall time beside the thread's CPU time over it, read from the round its wall
/// row is judged on, so both are that round's frames; then that round's CPU frames by the kind of core they ended
/// on, each with its time on a core. Nothing where no round read the thread's CPU time (a log from before it).
fn spans_table(out: &mut String, rounds: &Rounds) {
    if !rounds.rounds.iter().any(|round| round.log.timed("cpu", SPANS[0].1).is_some()) {
        return;
    }
    let _ = writeln!(
        out,
        "Work and waits (cpu phase): each span's wall time beside the frame thread's CPU time over it, p50 / p95 / \
         worst, from the round its wall row is judged on. What the wall has over the CPU, the thread spent off its \
         core: waiting on the GPU, the encoders' workers or the driver, or set aside by the machine's other work. \
         The last column is the wall's median less the on-core median, a difference of medians, not the median \
         frame's time off its core, so it can read 0 where most frames wait. The bench draws offscreen, so its GPU \
         wait stands where a window's acquire would block on a GPU behind it. A thread's CPU time is read on macOS, \
         iOS, Linux and Android; Windows reads none, so there every on-core figure is not read.\n"
    );
    let _ = writeln!(out, "| Span | Wall | On core | Wall p50 less on-core p50 |");
    let _ = writeln!(out, "|---|---|---|---|");
    let mut judged_frame = None;
    for (wall, on_core) in SPANS {
        let (cell, core, off) = match rounds.judged("cpu", wall) {
            TimedCell::Round(round, timed) => {
                if wall == SPANS[0].0 {
                    judged_frame = Some(round);
                }
                let log = &rounds.rounds.iter().find(|r| r.round == round).expect("the judged round").log;
                match log.timed("cpu", on_core) {
                    Some(Entry::Read(core)) => (
                        format!("{} (r{round})", figures(&timed, false)),
                        figures(&core, false),
                        ms((timed.p50 - core.p50).max(0.0)),
                    ),
                    Some(Entry::NotExercised) | None => (
                        format!("{} (r{round})", figures(&timed, false)),
                        "not read".to_owned(),
                        String::new(),
                    ),
                }
            }
            other => (timed_text(&other).0, String::new(), String::new()),
        };
        let _ = writeln!(out, "| {} | {cell} | {core} | {off} |", title(wall));
    }
    let _ = writeln!(out);
    let Some(round) = judged_frame.and_then(|round| rounds.rounds.iter().find(|r| r.round == round)) else {
        return;
    };
    let cores: Vec<_> = round.log.by_core.iter().filter(|((phase, _), _)| phase == "cpu").collect();
    if cores.is_empty() {
        return;
    }
    let _ = writeln!(
        out,
        "Its CPU frames by the kind of core they ended on (r{}), its performance level and the OS's name for it, p50 \
         / p95, and those over 4 ms of CPU frame (M6 J3's kill line):\n",
        round.round
    );
    let _ = writeln!(out, "| Core | Frames | Share | CPU frame | On core | Over 4 ms |");
    let _ = writeln!(out, "|---|---|---|---|---|---|");
    for ((_, core), by) in cores {
        let on_core = match (by.on_core_p50, by.on_core_p95) {
            (Some(p50), Some(p95)) => format!("{} / {}", ms(p50), ms(p95)),
            _ => "not read".to_owned(),
        };
        let tails = by.over_4ms.map_or_else(|| "not read".to_owned(), thousands);
        let _ = writeln!(
            out,
            "| {} | {} | {:.1}% | {} / {} | {on_core} | {tails} |",
            by.level.map_or_else(|| capital(core), |level| format!("{} (level {level})", capital(core))),
            thousands(by.samples),
            by.share * 100.0,
            ms(by.cpu_p50),
            ms(by.cpu_p95)
        );
    }
    let _ = writeln!(out);
}

/// The frames each round's phases left out of every row (M6 B3), by reason: a fight's restarts, its frames outside
/// `--bench-ticks` (M6 B5), the GPU phase's frames whose timings never came back or came back short (of `gpu frame`
/// alone) and a plain bench's warm-up, each a row with its count, its CPU frame and what it allocated. Nothing where
/// no round logged them (a log from before they were).
fn excluded_table(out: &mut String, rounds: &Rounds) {
    if !rounds.rounds.iter().any(|round| !round.log.excluded.is_empty()) {
        return;
    }
    let _ = writeln!(
        out,
        "Frames left out of the rows: a frame that starts a fight over (or a walk's tour), one a fight drew outside \
         the ticks its unit reads (`outside`, since M6 B5, a unit with `--bench-ticks` only), in the GPU phase one \
         whose timings never came back (`untimed`) or came back with a pair dropped, which `gpu frame` can't read \
         though a pass row reads its passes that decoded (`incomplete`, since B3's review), and a plain bench's \
         warm-up, each phase's by reason, every round. Times in \
         ms, p50 / worst, a fight's worst frame's tick and its time on the thread's core beside it; a restart's own time within its frame, which \
         exit test 4 proposes holding under 1 ms a frame (shown, judged on nothing), and since M6 J2 the most it \
         allocated on the frame's thread; allocations of the whole frames, all of them and the most in one, the \
         warm-up pool's work beside them included. Since J2 a fight's restart spans several frames (asked, waited \
         for, stood), so its frames and CPU frame don't compare with a log from before; its own time does.\n"
    );
    let _ = writeln!(
        out,
        "| Round | Phase | Left out for | Frames | CPU frame | On core, worst | Restart | Allocations |"
    );
    let _ = writeln!(out, "|---|---|---|---|---|---|---|---|");
    for round in &rounds.rounds {
        for ((phase, reason), excluded) in &round.log.excluded {
            if excluded.frames == 0 {
                let _ = writeln!(out, "| r{} | {phase} | {reason} | none | | | | |", round.round);
                continue;
            }
            let restart = if reason == "restart" {
                let own = excluded.restart_allocations_worst.map_or_else(String::new, |count| {
                    format!(", {} allocated on its thread", thousands(count))
                });
                excluded.restart_worst.map_or_else(
                    || "not read".to_owned(),
                    |worst| format!("{} / {}{own}", ms(excluded.restart_p50), ms(worst)),
                )
            } else {
                String::new()
            };
            let _ = writeln!(
                out,
                "| r{} | {phase} | {reason} | {} | {} / {}{} | {} | {restart} | {} / {} |",
                round.round,
                thousands(excluded.frames),
                ms(excluded.cpu_p50),
                ms(excluded.cpu_worst),
                excluded.worst_tick.map_or_else(String::new, |tick| format!(" @ tick {tick}")),
                excluded.on_core_worst.map_or_else(|| "not read".to_owned(), ms),
                thousands(excluded.allocations),
                thousands(excluded.allocations_worst)
            );
        }
    }
    let _ = writeln!(out);
}

/// Each round's overlapped phases (M6 B7, `--bench-overlap`), a row each: whether the frames were CPU- or
/// GPU-limited and the queue on the GPU's clock. Nothing where no round overlapped.
fn overlap_table(out: &mut String, rounds: &Rounds) {
    if !rounds.rounds.iter().any(|round| !round.log.overlap.is_empty()) {
        return;
    }
    let _ = writeln!(
        out,
        "Overlapped (each frame waits for the frame two back): `gpu` where most frames' CPU waited on the GPU, `cpu` \
         where it found the frame done, so a CPU-limited tier is one a render thread would serve. On the GPU's clock, \
         lined up as the bench says: the work queued ahead of a frame at its submit and its age to its GPU end. Times \
         in ms; the frames read, a frame and the one before it timed, beside those timed of the phase's.\n"
    );
    let _ = writeln!(
        out,
        "| Round | Phase | Limited | Waited | Lined up by | Queued ahead, p50 / p95 | Age, p50 / p95 / worst | Frames read |"
    );
    let _ = writeln!(out, "|---|---|---|---|---|---|---|---|");
    for round in &rounds.rounds {
        for (phase, overlap) in &round.log.overlap {
            let of = match (overlap.timed, overlap.phase_frames) {
                (Some(timed), Some(phase_frames)) => {
                    format!(" ({} timed of {})", thousands(timed), thousands(phase_frames))
                }
                _ => String::new(),
            };
            let _ = writeln!(
                out,
                "| r{} | {phase} | {} | {:.1}% | {} | {} / {} | {} / {} / {} | {}{of} |",
                round.round,
                overlap.limited,
                overlap.waited_pct,
                overlap.lined_up_by,
                ms(overlap.behind[0]),
                ms(overlap.behind[1]),
                ms(overlap.queue_age[0]),
                ms(overlap.queue_age[1]),
                ms(overlap.queue_age[2]),
                thousands(overlap.frames),
            );
        }
    }
    let _ = writeln!(out);
}

/// Each round of a timed run, a row each (M6 B1): the display's lock beside its floor for the round's slow
/// frames and the chance of reading it with no lock, whether the exit run's rule voids the round, and its GPU
/// frame where it doesn't.
fn rounds_table(out: &mut String, rounds: &Rounds) {
    let _ = writeln!(
        out,
        "Rounds: the display's 60 Hz lock voids a round where N frames spread evenly read a lock this high at one \
         period with a chance under {} (Rayleigh's test; m6-plan §3, \"Void rounds\", since M6 B0), and at {:.2} \
         in a log with no slow-frame count; a busy machine voids a round too, its CPU rows with it, and a void \
         round's GPU rows are judged on nothing and read only in the diagnostic. Beside each lock, its floor, \
         about 1/√N for the N slow frames it is read over, which chance alone reads. The bench takes the highest \
         lock of the periods it tries, so the chance at any one of them is somewhat higher than the one shown: the \
         rule voids on the safe side.\n",
        verdict::LOCK_CHANCE,
        verdict::LOCK_VOID
    );
    let _ = writeln!(out, "| Round | Lock | Floor | Chance with no lock | Gpu frame |");
    let _ = writeln!(out, "|---|---|---|---|---|");
    for round in &rounds.rounds {
        let reading = round.log.gpu_reading.as_ref();
        let (lock, floor, chance) = match (round.lock(), reading) {
            (Some(lock), _) => (
                format!("{:.3}", lock.lock),
                lock.floor().map_or_else(String::new, |floor| {
                    format!("{floor:.3} ({} slow frames)", thousands(lock.slow_frames))
                }),
                lock.chance().map_or_else(String::new, chance_text),
            ),
            (None, Some(reading)) => (
                format!("not read ({} slow frames, too few)", thousands(reading.slow_frames)),
                String::new(),
                String::new(),
            ),
            (None, None) => ("not logged".to_owned(), String::new(), String::new()),
        };
        let frame = match round.log.timed("gpu", "gpu frame") {
            _ if round.void() => "void".to_owned(),
            Some(Entry::Read(timed)) => figures(&timed, true),
            Some(Entry::NotExercised) => "not exercised".to_owned(),
            // A plain bench's is a mean over its timed frames.
            None => round
                .log
                .fields
                .get("gpu_frame_us")
                .map_or_else(|| "missing".to_owned(), |mean| format!("{} mean", ms(*mean))),
        };
        let name =
            if round.void() { format!("r{} **void**", round.round) } else { format!("r{}", round.round) };
        let _ = writeln!(out, "| {name} | {lock} | {floor} | {chance} | {frame} |");
    }
    let _ = writeln!(out);
    for round in rounds.rounds.iter().filter(|r| r.void()) {
        let mut peaks = Vec::new();
        for name in ["secondary motion", "texture streaming"] {
            if let Some(Entry::Read(timed)) = round.log.timed("cpu", name) {
                peaks.push(format!("{name} {}", ms(timed.worst)));
            }
        }
        if let Some(us) = round.restart() {
            peaks.push(format!("restart {}", ms(us)));
        }
        if !peaks.is_empty() {
            let _ = writeln!(
                out,
                "r{} CPU peaks excluded from exit 4 (ms): {}.\n",
                round.round,
                peaks.join(", ")
            );
        }
    }
}

/// A timed row's cells as a verdict reads it: its figure, and where the backend overlaps its passes the figure a
/// GPU row's verdict reads (fixed after B1's review, M6 backfill), then the over-budget note of whichever is
/// judged. There a pass row's every-frame figure is read by no verdict, so it goes unmarked, and its frames with
/// no upload in flight take the mark; the frame is judged on every frame, and the prepasses and shadows as one.
/// Where the passes don't overlap, `gpu depth only` is read by no verdict, the prepasses and shadows being judged
/// apart, so it goes unmarked with a note saying so (fixed after the backfill fix's review).
fn judged_cells(rounds: &Rounds, phase: &str, row: &str) -> (String, Option<String>, String) {
    let judged = rounds.judged(phase, row);
    let overlapped = phase == "gpu" && rounds.overlaps();
    if every_frame_judged(rounds, phase, row) {
        let (cell, over) = timed_text(&judged);
        return (cell, overlapped.then(|| "every frame, as read".to_owned()), over);
    }
    let read = unmarked_text(&judged);
    if !overlapped {
        let apart = format!("{} and {}", title(verdict::DEPTH_ROWS[0]), title(verdict::DEPTH_ROWS[1]));
        return (format!("{read}; not judged: {apart} are judged apart"), None, String::new());
    }
    if verdict::DEPTH_ROWS.contains(&row) {
        return (read, Some(format!("read as one: {}", title(verdict::DEPTH_ONLY))), String::new());
    }
    let (quiet, over) = match rounds.quiet(phase, row) {
        QuietCell::Round(round, quiet, budget) => (
            format!("{} (r{round}, {} frames)", quiet_figures(&quiet, budget), thousands(quiet.samples)),
            budget.map_or_else(String::new, |budget| {
                over_note(&[("p50", quiet.p50), ("p95", quiet.p95)], budget)
            }),
        ),
        QuietCell::Few => {
            ("read on no round: under a tenth of its frames free of uploads".to_owned(), String::new())
        }
        QuietCell::Void => ("every round void".to_owned(), String::new()),
        QuietCell::Unread => (read.clone(), String::new()),
    };
    (read, Some(quiet), over)
}

/// Whether a verdict reads a timed row's every-frame figure, which is then marked: every CPU row's, and on the GPU
/// the frame's alone where the backend overlaps its passes (a pass row is read on its frames with no upload in
/// flight), every row's but `gpu depth only` where it doesn't (the prepasses and shadows judged apart).
fn every_frame_judged(rounds: &Rounds, phase: &str, row: &str) -> bool {
    phase != "gpu" || if rounds.overlaps() { row == "gpu frame" } else { row != verdict::DEPTH_ONLY }
}

/// A timed cell's text with nothing marked, for a figure no verdict reads.
fn unmarked_text(cell: &TimedCell) -> String {
    match cell {
        TimedCell::Round(round, timed) => format!("{} (r{round})", figures(timed, false)),
        other => timed_text(other).0,
    }
}

/// A pass row's figures on the frames with no upload in flight, "p50 / p95 \[budget\]", each over it bold.
fn quiet_figures(quiet: &NoUpload, budget: Option<f64>) -> String {
    let mark = |value: f64| {
        let text = ms(value);
        if budget.is_some_and(|budget| value > budget) { format!("**{text}**") } else { text }
    };
    let budget = budget.map_or_else(String::new, |budget| format!(" [{}]", trim(budget / 1000.0)));
    format!("{} / {}{budget}", mark(quiet.p50), mark(quiet.p95))
}

/// A timed cell's text, the round named, and its over-budget note.
fn timed_text(cell: &TimedCell) -> (String, String) {
    match cell {
        TimedCell::Missing => ("missing".to_owned(), String::new()),
        TimedCell::NotExercised => ("not exercised".to_owned(), String::new()),
        TimedCell::Void => ("every round void".to_owned(), String::new()),
        TimedCell::Round(round, timed) => {
            let over = timed.budget.map_or_else(String::new, |budget| {
                over_note(&[("p50", timed.p50), ("p95", timed.p95), ("worst", timed.worst)], budget)
            });
            (format!("{} (r{round})", figures(timed, true)), over)
        }
    }
}

/// "p50 / p95 / worst @ metres \[budget\]", each over the budget bold where `marked`: the judged round's are, the
/// diagnostic's aren't, since nothing judges them.
fn figures(timed: &Timed, marked: bool) -> String {
    let mark = |value: f64| {
        let text = ms(value);
        if marked && timed.budget.is_some_and(|budget| value > budget) { format!("**{text}**") } else { text }
    };
    let at = timed.walked.map_or_else(String::new, |metres| format!(" @ {metres:.1}"));
    let budget = timed.budget.map_or_else(String::new, |budget| format!(" [{}]", trim(budget / 1000.0)));
    format!("{} / {} / {}{at}{budget}", mark(timed.p50), mark(timed.p95), mark(timed.worst))
}

/// "p95 ×1.24, worst ×7.19" for whichever readings pass `budget`.
fn over_note(readings: &[(&str, f64)], budget: f64) -> String {
    if budget <= 0.0 {
        return String::new();
    }
    readings
        .iter()
        .filter(|(_, value)| *value > budget)
        .map(|(name, value)| format!("{name} ×{:.2}", value / budget))
        .collect::<Vec<_>>()
        .join(", ")
}

fn count_table(out: &mut String, rounds: &Rounds, beside: Option<&Rounds>, beside_name: &str, rows: &[&str]) {
    let _ = writeln!(out, "Counts ({} phase), p50 / p95 / worst @ metres:\n", phase_of_counts(rounds));
    count_rows(out, rounds, beside.map(|beside| (beside, beside_name)), rows, true);
    let _ = writeln!(out);
}

fn count_rows(
    out: &mut String,
    rounds: &Rounds,
    beside: Option<(&Rounds, &str)>,
    rows: &[&str],
    header: bool,
) {
    let phase = phase_of_counts(rounds);
    if header {
        let base = beside.map_or("baseline", |(_, name)| name);
        let _ = writeln!(out, "| Row | Read | {base} | Over |");
        let _ = writeln!(out, "|---|---|---|---|");
    }
    for row in rows {
        let cell = rounds.counted(phase, row);
        let (text, over) = count_text(&cell);
        if header {
            let base = beside.map_or_else(
                || "none".to_owned(),
                |(beside, _)| count_text(&beside.counted(phase_of_counts(beside), row)).0,
            );
            let _ = writeln!(out, "| {} | {text} | {base} | {over} |", title(row));
        } else {
            let _ = writeln!(out, "| {} | {text} | {over} |", title(row));
        }
    }
}

/// The phase a unit's counts come from: `cpu` for a measured bench, `drawn` for a counting one.
fn phase_of_counts(rounds: &Rounds) -> &'static str {
    let counting =
        rounds.rounds.iter().any(|round| round.log.counted.iter().any(|((phase, _), _)| phase == "drawn"));
    if counting { "drawn" } else { "cpu" }
}

fn count_text(cell: &CountCell) -> (String, String) {
    match cell {
        CountCell::Missing => ("missing".to_owned(), String::new()),
        CountCell::NotExercised => ("not exercised".to_owned(), String::new()),
        CountCell::Differs(readings) => {
            // Each round's figures, marked against the budget as one round's would be, and how far the round
            // that went furthest over went: a row over in any round stays over.
            let budget = readings.iter().find_map(|(_, c)| c.budget);
            let mark = |value: u64| {
                let text = thousands(value);
                if budget.is_some_and(|budget| value > budget) { format!("**{text}**") } else { text }
            };
            let over = budget.map_or_else(String::new, |budget| {
                readings
                    .iter()
                    .max_by_key(|(_, c)| c.worst)
                    .map(|(round, c)| {
                        let note = over_note(
                            &[("p50", c.p50 as f64), ("p95", c.p95 as f64), ("worst", c.worst as f64)],
                            budget as f64,
                        );
                        if note.is_empty() { note } else { format!("{note} (r{round})") }
                    })
                    .unwrap_or_default()
            });
            (
                format!(
                    "differs between rounds: {}{}",
                    readings
                        .iter()
                        .map(|(round, c)| format!(
                            "r{round} {} / {} / {}",
                            mark(c.p50),
                            mark(c.p95),
                            mark(c.worst)
                        ))
                        .collect::<Vec<_>>()
                        .join("; "),
                    budget.map_or_else(String::new, |budget| format!(" [{}]", thousands(budget)))
                ),
                over,
            )
        }
        CountCell::Read(counted) => {
            let mark = |value: u64| {
                let text = thousands(value);
                if counted.budget.is_some_and(|budget| value > budget) { format!("**{text}**") } else { text }
            };
            let at = counted.walked_dm.map_or_else(String::new, |dm| format!(" @ {:.1}", dm as f64 / 10.0));
            let budget =
                counted.budget.map_or_else(String::new, |budget| format!(" [{}]", thousands(budget)));
            let over = counted.budget.map_or_else(String::new, |budget| {
                over_note(
                    &[
                        ("p50", counted.p50 as f64),
                        ("p95", counted.p95 as f64),
                        ("worst", counted.worst as f64),
                    ],
                    budget as f64,
                )
            });
            (
                format!(
                    "{} / {} / {}{at}{budget}",
                    mark(counted.p50),
                    mark(counted.p95),
                    mark(counted.worst)
                ),
                over,
            )
        }
    }
}

/// The process's most through either lap in any round, in MiB: what exit test 2 holds to §3.1.
fn process_most(rounds: &Rounds) -> Option<f64> {
    rounds
        .rounds
        .iter()
        .flat_map(|round| {
            LAPS.iter().filter_map(|(phase, _)| round.log.memory.get(*phase)?.fields.get("process_mib"))
        })
        .map(|values| values[1])
        .reduce(f64::max)
}

fn memory_table(out: &mut String, tier: &Tier, rounds: &Rounds, beside: Option<&Rounds>, beside_name: &str) {
    let _ = writeln!(
        out,
        "Memory through the cold lap (`first`) and the warm lap (`cpu`), MiB, start / most / end, the most of the \
         rounds, the process's most against spec §3.1. On unified memory the process's footprint holds what the GPU \
         allocates too, so it stands for RAM and VRAM together against §3.1's RAM figure; a discrete GPU's VRAM (6 \
         and 3 GB on the desktops) is owed to one:\n"
    );
    let _ = writeln!(out, "| | Cold lap | Warm lap | {beside_name} (cold) | §3.1 |");
    let _ = writeln!(out, "|---|---|---|---|---|");
    let memory = |rounds: &Rounds, phase: &str, field: &str| -> String {
        let read: Vec<[f64; 3]> = rounds
            .rounds
            .iter()
            .filter_map(|round| round.log.memory.get(phase)?.fields.get(field).copied())
            .collect();
        if read.is_empty() {
            return "missing".to_owned();
        }
        let most = |index: usize| read.iter().map(|values| values[index]).fold(f64::MIN, f64::max);
        let budget = tier.memory_mib.filter(|_| field == "process_mib").map(f64::from);
        let peak = most(1);
        let peak = if budget.is_some_and(|budget| peak > budget) {
            format!("**{peak:.1}**")
        } else {
            format!("{peak:.1}")
        };
        format!("{:.1} / {peak} / {:.1}", most(0), most(2))
    };
    for (field, name) in MEMORY {
        let base = beside.map_or_else(|| "none".to_owned(), |beside| memory(beside, "first", field));
        let budget = match (field, tier.memory_mib) {
            ("process_mib", Some(budget)) => thousands(u64::from(budget)),
            _ => String::new(),
        };
        let _ = writeln!(
            out,
            "| {name} | {} | {} | {base} | {budget} |",
            memory(rounds, "first", field),
            memory(rounds, "cpu", field)
        );
    }
    let budget = rounds.rounds.iter().find_map(|round| round.log.memory.get("first")?.texture_budget_mib);
    if let Some(budget) = budget {
        let _ = writeln!(out, "| Texture pool's budget | {budget:.1} | | | |");
    }
    let startup = |rounds: &Rounds| -> String {
        rounds
            .rounds
            .iter()
            .filter_map(|round| round.log.startup_ms)
            .reduce(f64::min)
            .map_or_else(|| "missing".to_owned(), |ms| format!("{:.2} s", ms / 1000.0))
    };
    let base = beside.map_or_else(|| "none".to_owned(), startup);
    let _ = writeln!(out, "| Load, warm (the least of the rounds) | {} | | {base} | |\n", startup(rounds));
}

/// The laps a timed walk's streaming and trips are read over (M5 Z3): the cold one, where every surface comes into
/// view from its tail and every pack is read for the first time, and the warm one after it, which finds resident
/// what the first raised. Exit test 2 reads the worse.
const LAPS: [(&str, &str); 2] = [("first", "cold lap"), ("cpu", "warm lap")];

/// Whether a run is paced at the tier's rate on this tier, and so whether exit test 2's 30 frames judge its waits
/// (M5 Z2, the orchestrator's ruling).
fn pace_note(run: &Run, tier: &Tier) -> String {
    match run.pace(&tier.name) {
        Some(rate) => format!(
            "**Paced** at {rate} frames a second (`--bench-pace`), a game's frames: exit test 2's 30 frames judge its \
             waits on rounds within the load limits."
        ),
        None => {
            "**Not paced:** its frames run as fast as this Mac draws them, so 30 of them aren't 30 at the \
                 tier's rate; exit test 2 shows its waits beside the verdicts and judges them on nothing."
                .to_owned()
        }
    }
}

/// Exit test 2's rows: a counting walk's one phase, or a timed walk's two laps side by side, the worse lap's
/// figure over its budget named.
fn streaming_table(
    out: &mut String,
    run: &Run,
    tier: &Tier,
    rounds: &Rounds,
    beside: Option<&Rounds>,
    beside_name: &str,
) {
    let _ = writeln!(out, "{}\n", pace_note(run, tier));
    if phase_of_counts(rounds) == "drawn" {
        count_table(out, rounds, beside, beside_name, &STREAMING);
        return;
    }
    let _ = writeln!(
        out,
        "Streaming on both laps, p50 / p95 / worst @ metres: the cold lap (`first`), where every surface comes \
         into view from its tail, and the warm lap (`cpu`), after the first raised what it passed. Exit test 2 \
         reads the worse.\n"
    );
    let _ = writeln!(out, "| Row | Cold lap | Warm lap | {beside_name} (warm) | Over (the worse lap) |");
    let _ = writeln!(out, "|---|---|---|---|---|");
    for row in STREAMING {
        let cells = LAPS.map(|(phase, _)| rounds.counted(phase, row));
        let [(cold, cold_over), (warm, warm_over)] = [count_text(&cells[0]), count_text(&cells[1])];
        let (over, lap) = if cell_worst(&cells[0]) >= cell_worst(&cells[1]) {
            (cold_over, "cold")
        } else {
            (warm_over, "warm")
        };
        let over = if over.is_empty() { over } else { format!("{over} ({lap})") };
        let base = beside.map_or_else(
            || "none".to_owned(),
            |beside| count_text(&beside.counted(phase_of_counts(beside), row)).0,
        );
        let _ = writeln!(out, "| {} | {cold} | {warm} | {base} | {over} |", title(row));
    }
    let _ = writeln!(out);
}

/// A count cell's worst frame, the most of any round's: what makes one lap the worse.
fn cell_worst(cell: &CountCell) -> u64 {
    match cell {
        CountCell::Read(counted) => counted.worst,
        CountCell::Differs(readings) => readings.iter().map(|(_, counted)| counted.worst).max().unwrap_or(0),
        CountCell::NotExercised | CountCell::Missing => 0,
    }
}

/// The GPU frame's timestamps are its passes', so the streamer's copies, submitted before the frame's first
/// pass, aren't in it. What a copy costs shows, if anywhere, in the wait past the GPU frame: this prints it on the
/// `gpu` lap's frames that raised a texture level against those that raised none, the valid rounds pooled (a
/// round the display's lock voids is left out, as the GPU tables leave it: fixed after B1's review, M6 backfill),
/// from the trace (none where the manifest takes none).
fn copies_note(out: &mut String, rounds: &Rounds) {
    let (mut raised, mut none) = (Vec::new(), Vec::new());
    let traced = || rounds.rounds.iter().filter(|round| round.trace.is_some());
    let mut omitted = 0;
    for trace in traced().filter(|round| !round.void()).filter_map(|round| round.trace.as_deref()) {
        // A delayed timestamp can leave one empty span. Read by frame so
        // dropping that sample never moves the next span to a different wait.
        let mut lines = trace.lines();
        let header: Vec<_> = lines.next().unwrap_or_default().split(',').collect();
        let column = |name: &str| header.iter().position(|&cell| cell == name);
        let Some(phase) = column("phase") else { continue };
        let indices = ["wait", "gpu_span", "levels_raised"].map(column);
        for line in lines {
            if line.split(',').nth(phase) != Some("gpu") {
                continue;
            }
            let values = indices.map(|index| {
                line.split(',')
                    .nth(index?)?
                    .parse::<f64>()
                    .ok()
                    .filter(|value| value.is_finite() && *value >= 0.0)
            });
            let [Some(wait), Some(span), Some(levels)] = values else {
                omitted += 1;
                continue;
            };
            if levels > 0.0 { &mut raised } else { &mut none }.push(wait - span);
        }
    }
    let spread = |gaps: &[f64]| match (percentile(gaps, 0.5), percentile(gaps, 0.95)) {
        (Some(p50), Some(p95)) => format!("p50 {p50:.0} / p95 {p95:.0} µs ({} frames)", gaps.len()),
        _ => "no frames".to_owned(),
    };
    // Traces of void rounds alone read as none, said as that rather than as no trace.
    let void_only = traced().next().is_some() && traced().all(Round::void);
    let unread = if void_only {
        "every traced round void"
    } else if traced().next().is_some() {
        "trace with no usable GPU samples"
    } else {
        "no trace"
    };
    let _ = writeln!(
        out,
        "- **The GPU frame leaves out the streamer's copies:** they are submitted before the frame's first pass, \
         outside its timestamps. The wait past the GPU frame (the `gpu` lap, the valid rounds pooled), where a \
         copy's cost would show: on frames that raised a level: {}; on frames that raised none: {}. Omitted {omitted} incomplete GPU samples.\n",
        if raised.is_empty() && none.is_empty() { unread.to_owned() } else { spread(&raised) },
        if raised.is_empty() && none.is_empty() { unread.to_owned() } else { spread(&none) },
    );
}

fn streaming_notes(out: &mut String, rounds: &Rounds) {
    // Each lap's column: the worst frame of any round, which bounds every surface's wait, and the worst of the
    // rounds' 99th percentiles of frames, which bounds nothing and stands beside it, named as that. Then the
    // worse lap, by its worst.
    let lap = |phase: &str| {
        rounds
            .rounds
            .iter()
            .filter_map(|round| {
                let column = trace_column(round.trace.as_deref()?, phase, "worst_texture_debt")?;
                let worst = column.iter().copied().reduce(f64::max)?;
                Some((worst, percentile(&column, 0.99)?))
            })
            .reduce(|(worst, p99), (other, other_p99)| (worst.max(other), p99.max(other_p99)))
    };
    let bound = LAPS
        .iter()
        .filter_map(|&(phase, name)| Some((lap(phase)?, name)))
        .reduce(|worse, other| if other.0.0 > worse.0.0 { other } else { worse });
    let _ = writeln!(
        out,
        "- **A surface newly in view at its level within 30 frames (exit test 2):** {}. A conservative bound, not \
         the row itself: the trace's column is each frame's most frames any texture has been in debt, so its worst \
         frame bounds every surface's wait and the exit test's 99th percentile of surfaces with it; a percentile \
         of frames bounds no surface's wait. A finer counter is built only if the bound fails.",
        match bound {
            Some(((worst, p99), lap)) => format!(
                "{} (the column's worst frame in any round, on the {lap}, the worse); the frames' 99th \
                 percentile {p99:.0}, the worst of the rounds'",
                if worst > 30.0 {
                    format!("**{worst:.0} frames**, over 30")
                } else {
                    format!("{worst:.0} frames")
                }
            ),
            None => "no trace (the run takes none): the worst texture debt frames row's worst bounds it"
                .to_owned(),
        }
    );
    let _ = writeln!(
        out,
        "- **Nothing loaded on the frame's thread:** the `frame thread loads` row (budget 0, `not exercised` at 0), \
         and the waits for a texture's level each phase's `texture waits` line holds; the verdicts judge both."
    );
    let _ = writeln!(
        out,
        "- **Arrivals held to their bound** (exit test 2 fails on any above 0): {}.\n",
        held_arrivals(rounds)
    );
}

/// Each round's and phase's `arrival_held_to_bound` (M5 Z2), bold above 0; "not printed" where its reasons line
/// is from before the field, which is not 0.
fn held_arrivals(rounds: &Rounds) -> String {
    let read: Vec<String> = rounds
        .rounds
        .iter()
        .flat_map(|round| {
            round.log.wait_reasons.iter().map(move |(phase, reasons)| match reasons.arrival_held_to_bound {
                Some(0) => format!("r{} {phase} 0", round.round),
                Some(held) => format!("r{} {phase} **{held}**", round.round),
                None => format!("r{} {phase} not printed", round.round),
            })
        })
        .collect();
    if read.is_empty() { "no texture wait reasons line".to_owned() } else { read.join(", ") }
}

fn trips(out: &mut String, rounds: &Rounds) {
    let _ = writeln!(
        out,
        "Trips on both laps, frames and ms from the exit: the cold lap reads its packs for the first time, the warm \
         lap again.\n"
    );
    let mut any = false;
    for (phase, lap) in LAPS {
        for round in &rounds.rounds {
            for (index, trip) in round.log.trips.get(phase).into_iter().flatten().enumerate() {
                any = true;
                let steps: Vec<String> = ["covered", "swapped", "first_cells", "clear"]
                    .iter()
                    .map(|step| format!("{step} {}", trip.steps.get(*step).map_or("missing", String::as_str)))
                    .collect();
                let p99 = trip.frame_p99_us.map_or_else(|| "missing".to_owned(), ms);
                let _ = writeln!(
                    out,
                    "- {lap} r{} trip {index}: {}; frame p99 {p99}",
                    round.round,
                    steps.join(", ")
                );
            }
            let floor = round.trace.as_deref().and_then(|trace| {
                let capacity = trace_samples(trace, phase, "mesh_pool_capacity")?.next_back()?;
                let floor = trace_samples(trace, phase, "mesh_pool_floor")?.next_back()?;
                Some((capacity, floor))
            });
            match floor {
                Some((capacity, floor)) => {
                    let back = if capacity <= floor { "back at its floor" } else { "**above its floor**" };
                    let _ = writeln!(
                        out,
                        "- {lap} r{}: at the lap's last frame the mesh pool is {back} ({} B against {} B)",
                        round.round,
                        thousands(capacity as u64),
                        thousands(floor as u64)
                    );
                }
                None => {
                    let _ =
                        writeln!(out, "- {lap} r{}: the mesh pool's floor: missing (no trace)", round.round);
                }
            }
        }
    }
    if !any {
        let _ = writeln!(out, "- no trip on either lap: missing");
    }
    let _ = writeln!(out);
}

fn pipeline_phases(run: &Run) -> &'static [&'static str] {
    if !run.args.iter().any(|arg| arg == "--draw-every") {
        &["first", "cpu", "gpu"]
    } else if run.kind() == Kind::Fights {
        &["first"]
    } else {
        &["drawn"]
    }
}

/// Exit test 7 already counts a judged phase's failures, including on a device.
/// Keep the same detail in its table without charging the run twice.
fn pipelines(
    out: &mut String,
    failures: &mut Vec<String>,
    run: &Run,
    tier: &Tier,
    rounds: &Rounds,
    arm: &str,
) {
    let judged = run.serves.contains(&7)
        && run.stands_in.is_none()
        && (!run.devices.is_empty() || !run.serves.contains(&3));
    let arm = if arm.is_empty() { String::new() } else { format!(" {arm}") };
    let unit = format!("{}{arm} on {}", run.name, tier.name);
    let _ = writeln!(out, "Pipelines built after the load ({unit}, exit test 7, by counts):\n");
    for round in &rounds.rounds {
        for (phase, built) in &round.log.pipelines {
            let _ = writeln!(out, "- r{} {phase}: {built}", round.round);
        }
        for problem in round.log.pipeline_failures(pipeline_phases(run)) {
            let _ = writeln!(out, "- **Fail** r{} {problem}", round.round);
            if !judged {
                failures.push(format!("{unit}: r{} {problem}", round.round));
            }
        }
    }
    let _ = writeln!(out);
}

/// Holds each phase of a run under a running day to one starting hour. A counting run has one phase, whose
/// `zone walk` line gives no hour, and nothing to hold it to.
fn day_check(
    out: &mut String,
    failures: &mut Vec<String>,
    run: &Run,
    tier: &Tier,
    rounds: &Rounds,
    label: &str,
) {
    if pipeline_phases(run).len() < 2 {
        return;
    }
    let _ = writeln!(out, "{label}The running day (each phase must start the tour at one hour):\n");
    for round in &rounds.rounds {
        let hours: Vec<(String, f64)> = round
            .log
            .pipelines
            .iter()
            .filter_map(|(phase, built)| Some((phase.clone(), built.first_hour?)))
            .collect();
        let text: Vec<String> = hours.iter().map(|(phase, hour)| format!("{phase} {hour:.4}")).collect();
        let same = hours.windows(2).all(|pair| (pair[0].1 - pair[1].1).abs() < 1e-3);
        let _ = writeln!(
            out,
            "- r{}: each phase's first frame at hour {}{}",
            round.round,
            text.join(", "),
            if same { "" } else { ": **not one hour**" }
        );
        if !same || hours.is_empty() {
            failures.push(format!(
                "{label}{} on {}: r{} the day's phases started at different hours ({})",
                run.name,
                tier.name,
                round.round,
                text.join(", ")
            ));
        }
    }
    let _ = writeln!(out);
}

/// A pair's row of its CPU frames over 4 ms (M6 J3's kill line), under its timed rows.
const TAILS_ROW: &str = "frames over 4 ms";

/// A pair's [`TAILS_ROW`] cell: each round's frames over 4 ms of CPU frame in its cpu phase, the part on the chip's
/// performance level 1 beside it (`frames by core`), by its name's initial (E on the MacBook's M5, P on the Mac
/// Studio's M5 Max), round by round, since the kill line reads the count on a valid round.
/// `None` where no round counted them (a log from before M6 J3, or one with no core kinds).
fn tails_cell(rounds: &Rounds) -> Option<String> {
    let cells: Vec<String> = rounds
        .rounds
        .iter()
        .filter_map(|round| {
            let cpu = || round.log.by_core.iter().filter(|((phase, _), _)| phase == "cpu");
            let total =
                cpu().map(|(_, by)| by.over_4ms).sum::<Option<u64>>().filter(|_| cpu().next().is_some())?;
            let level1 = || cpu().filter(|(_, by)| by.level == Some(1));
            let tails: u64 = level1().filter_map(|(_, by)| by.over_4ms).sum();
            let initial = level1()
                .find_map(|((_, core), _)| core.chars().next())
                .map_or('E', |initial| initial.to_ascii_uppercase());
            Some(format!("{} ({} {initial}) r{}", thousands(total), thousands(tails), round.round))
        })
        .collect();
    (!cells.is_empty()).then(|| cells.join(", "))
}

/// A pair's cell: the row as a timed row (gpu, then cpu phase), a count row, or a plain bench's field.
fn pair_cell(rounds: &Rounds, row: &str) -> String {
    if rounds.rounds.is_empty() {
        return "not run".to_owned();
    }
    for phase in ["gpu", "cpu"] {
        match rounds.judged(phase, row) {
            TimedCell::Round(round, timed) => {
                let every = format!("{} / {} (r{round})", ms(timed.p50), ms(timed.p95));
                return match pair_quiet(rounds, phase, row) {
                    Some(quiet) => format!("{every}; {quiet}"),
                    None => every,
                };
            }
            TimedCell::NotExercised => return "not exercised".to_owned(),
            TimedCell::Void => return "every round void".to_owned(),
            TimedCell::Missing => {}
        }
    }
    match rounds.counted(phase_of_counts(rounds), row) {
        CountCell::Read(counted) => {
            return format!("{} / {}", thousands(counted.p50), thousands(counted.worst));
        }
        cell @ (CountCell::Differs(_) | CountCell::NotExercised) => return count_text(&cell).0,
        CountCell::Missing => {}
    }
    match rounds.field(row) {
        // The share of frames that took the prepass's depth (M6 B9, F5): a prepass arm prices the prepass only
        // at all of them, so a mix says so.
        Some(Ok(value)) if row == MAIN_DEPTH_PREPASS => main_depth_share(value),
        Some(Ok(value)) if row.contains("_us") => ms(value),
        Some(Ok(value)) => trim(value),
        Some(Err(())) => "every round void".to_owned(),
        None => "missing".to_owned(),
    }
}

/// A pair's GPU pass row over its frames with no upload in flight (B9's owed figure, M6 Z1), beside the figure
/// over every frame: an upload's copies land in whichever passes are drawing, so a pair whose arms upload
/// differently can read its spread through them. It is the reading `Rounds::quiet` takes, the least no-upload p95
/// of the valid rounds with a tenth of their timed frames free of uploads, with that round's p50, the round and
/// its frames named. A pair is judged on nothing, so it is a diagnostic, labelled so as the least of rounds is.
/// `None` for the frame's own row and a CPU row, which log no such line, and for a log from before it.
fn pair_quiet(rounds: &Rounds, phase: &str, row: &str) -> Option<String> {
    const LABEL: &str = "no upload (diagnostic)";
    if !rounds.rounds.iter().any(|round| round.log.no_upload(phase, row).is_some()) {
        return None;
    }
    match rounds.quiet(phase, row) {
        QuietCell::Round(round, quiet, _) => Some(format!(
            "{LABEL} {} / {} (r{round}, {} frames)",
            ms(quiet.p50),
            ms(quiet.p95),
            thousands(quiet.samples)
        )),
        QuietCell::Few => Some(format!("{LABEL}: under a tenth of its frames free of uploads")),
        QuietCell::Void | QuietCell::Unread => None,
    }
}

/// Device runs are counts alone, each keyed by device, run and tier. They use no host
/// load limits or traces. Keep their checked readings for the verdicts and detail tables.
type DeviceRounds = BTreeMap<(usize, usize, usize), Rounds>;

fn checked_units<'a>(
    logs: &Path,
    units: &'a [Unit],
    failures: &mut Vec<String>,
) -> (BTreeMap<&'a str, Option<Status>>, DeviceRounds) {
    let mut statuses = BTreeMap::new();
    let mut devices = DeviceRounds::new();
    for unit in units {
        let mut status = Status::read(logs, &unit.name);
        let device = unit.device.map(|device| devices.entry((device, unit.run, unit.tier)).or_default());
        if status.as_ref().is_some_and(Status::complete) {
            match Status::checked_log(logs, &unit.name) {
                Ok(text) => {
                    if let Some(data) = device {
                        data.rounds.push(Round {
                            round: unit.round,
                            log: Log::parse(&text),
                            busy: None,
                            end_load: None,
                            trace: None,
                        });
                    }
                }
                Err(error) => {
                    failures.push(format!("{}: cannot read completed log: {error}", unit.name));
                    status = None;
                }
            }
        }
        statuses.insert(unit.name.as_str(), status);
    }
    (statuses, devices)
}

/// A run's rounds on a tier, one variant on this Mac: each round whose unit completed.
fn gather(
    inputs: &Inputs<'_>,
    units: &[Unit],
    statuses: &BTreeMap<&str, Option<Status>>,
    run: usize,
    tier: usize,
    variant: Option<usize>,
) -> Rounds {
    let mut rounds = Vec::new();
    let limits = LoadLimits::read(inputs.logs);
    for unit in units.iter().filter(|unit| {
        unit.run == run && unit.tier == tier && unit.variant == variant && unit.device.is_none()
    }) {
        let Some(Some(status)) = statuses.get(unit.name.as_str()) else { continue };
        if !status.complete() {
            continue;
        }
        let text =
            std::fs::read_to_string(inputs.logs.join(format!("{}.log", unit.name))).unwrap_or_default();
        // Paced counting walks time streaming waits, but other counts and device runs are
        // independent of this machine's load. A sitting's first unit's start is held to the
        // manifest's bound; a later one's, and every end, to its kind's limit, which the window's calibrating
        // sittings set: a bench's threads lift the load it leaves behind (`limits`).
        let manifest = inputs.manifest;
        let timed = manifest.runs[run].timed || manifest.runs[run].pace(&manifest.tiers[tier].name).is_some();
        let kind = manifest.runs[run].kind();
        let (start, end) =
            limits::bounds(manifest, limits.as_ref(), &manifest.tiers[tier].name, kind, status.opened);
        let started = status.load.filter(|&load| load > f64::from(start));
        let ended = status.load_end.filter(|&load| end.is_some_and(|end| load > f64::from(end)));
        let busy = [started, ended].into_iter().flatten().reduce(f64::max).filter(|_| timed);
        let end_load =
            status.load_end.filter(|&load| timed && end.is_none() && load > f64::from(manifest.load_bound));
        let mut log = Log::parse(&text);
        let run = &manifest.runs[run];
        if run.lines.iter().any(|line| line.test == 12 && line.row == "physical animation") {
            let tier = &manifest.tiers[tier];
            let frames = manifest.frames(run, tier, inputs.smoke.then_some(super::manifest::SMOKE));
            bursts::check(&mut log, run, tier, frames);
        }
        rounds.push(Round { round: unit.round, log, busy, end_load, trace: None });
    }
    rounds.sort_by_key(|round| round.round);
    Rounds { rounds }
}

/// Reads the frame traces of rounds [`gather`] made. Only the detail tables and the one-off labels read them:
/// loading them in `gather` would read these large files again for each exit test and each reference figure.
fn read_traces(rounds: &mut Rounds, logs: &Path, run: &Run, tier: &Tier, variant: Option<usize>) {
    for round in &mut rounds.rounds {
        let name = super::manifest::unit_name(run, tier, variant, None, round.round);
        round.trace = std::fs::read_to_string(logs.join(format!("{name}.csv"))).ok();
    }
}

/// The baseline's rounds of the run `name` on `tier`: its folder's `<name>.<tier>.r<n>.log`, every round there
/// but one recorded as failed. A round that can't be read, or whose log changed after it completed, is a failure,
/// named once however many runs stand beside it.
fn baseline(inputs: &Inputs<'_>, name: &str, tier: &Tier, failures: &mut Vec<String>) -> Option<Rounds> {
    let folder = inputs.baseline?;
    let prefix = format!("{name}.{}.r", tier.name);
    let mut rounds = Vec::new();
    for entry in std::fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        if path.extension().is_none_or(|ext| ext != "log") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else { continue };
        let Some(round) = stem.strip_prefix(&prefix).and_then(|n| n.parse::<u32>().ok()) else { continue };
        if round == 0 || stem != format!("{prefix}{round}") {
            continue;
        }
        let text = match path.with_extension("status").try_exists() {
            Ok(false) => std::fs::read_to_string(&path), // legacy baselines
            Ok(true) => match Status::read(folder, stem) {
                Some(status) if status.complete() => Status::checked_log(folder, stem),
                Some(_) => continue,
                None => Err(std::io::Error::other("its status doesn't read")),
            },
            Err(error) => Err(error),
        };
        match text {
            Ok(text) => {
                rounds.push(Round { round, log: Log::parse(&text), busy: None, end_load: None, trace: None })
            }
            Err(error) => {
                let why = format!("cannot read the baseline's {stem}: {error}");
                if !failures.contains(&why) {
                    failures.push(why);
                }
            }
        }
    }
    rounds.sort_by_key(|r| r.round);
    (!rounds.is_empty()).then_some(Rounds { rounds })
}

/// µs as ms, to B4's places: three under 10, two under 100, one past.
fn ms(micros: f64) -> String {
    let ms = micros / 1000.0;
    if ms < 10.0 {
        format!("{ms:.3}")
    } else if ms < 100.0 {
        format!("{ms:.2}")
    } else {
        format!("{ms:.1}")
    }
}

/// [`MAIN_DEPTH_PREPASS`]'s cell: every frame, none, or a mix, which no arm should read as clean.
fn main_depth_share(percent: f64) -> String {
    if percent >= 100.0 {
        "every frame".to_owned()
    } else if percent <= 0.0 {
        "no frame".to_owned()
    } else {
        format!("{}% of frames: a mix", trim(percent))
    }
}

/// A number without trailing zeros: 4.9, 12, 0.5.
fn trim(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn thousands(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// "desktop-high" as "Desktop-High", "cpu frame" as "Cpu frame".
fn title(name: &str) -> String {
    if name.contains('-') && !name.contains(' ') {
        return name.split('-').map(capital).collect::<Vec<_>>().join("-");
    }
    capital(name)
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scale/fixtures")
    }

    fn manifest() -> ScaleBench {
        ScaleBench::parse(&std::fs::read_to_string(fixtures().join("scale.ron")).unwrap()).unwrap()
    }

    #[test]
    fn the_opening_load_voids_a_paced_walk_but_not_a_walk_of_counts_alone() {
        let mut batch = manifest();
        let dir = std::env::temp_dir().join(format!("sapphire_scale_paced_{}", std::process::id()));
        let run = batch.runs.iter().position(|run| run.name == "counted").unwrap();
        for paced in [false, true] {
            if paced {
                batch.runs[run].args.push("--bench-pace=60".into());
            }
            let units = batch.every_unit(None);
            let status = Status {
                exit: Some(0),
                timed_out: false,
                seconds: 1.0,
                load: Some(12.0),
                load_end: None,
                opened: true,
                command: String::new(),
            };
            let statuses = units.iter().map(|unit| (unit.name.as_str(), Some(status.clone()))).collect();
            let inputs = Inputs {
                manifest: &batch,
                logs: &dir,
                baseline: None,
                reference: None,
                commit: "test",
                smoke: false,
            };
            let rounds = gather(&inputs, &units, &statuses, run, 0, None);
            assert_eq!(rounds.rounds[0].busy, paced.then_some(12.0));
        }
    }

    #[test]
    fn baseline_accepts_late_and_legacy_rounds_but_skips_recorded_failures() {
        let batch = manifest();
        let dir = std::env::temp_dir().join(format!("sapphire_scale_baseline_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        for round in [1, 5, 9] {
            let name = format!("tour.desktop-low.r{round}");
            std::fs::write(dir.join(format!("{name}.log")), "").unwrap();
            if round != 5 {
                Status {
                    exit: Some(i32::from(round == 1)),
                    timed_out: false,
                    seconds: 1.0,
                    load: None,
                    load_end: None,
                    opened: true,
                    command: String::new(),
                }
                .write(&dir, &name)
                .unwrap();
            }
        }
        let inputs = Inputs {
            manifest: &batch,
            logs: &dir,
            baseline: Some(&dir),
            reference: None,
            commit: "test",
            smoke: false,
        };
        let mut failures = Vec::new();
        let read = baseline(&inputs, "tour", &batch.tiers[0], &mut failures).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(read.rounds.iter().map(|round| round.round).collect::<Vec<_>>(), [5, 9]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn generate(baseline: bool) -> (String, Vec<String>) {
        let manifest = manifest();
        let (logs, base) = (fixtures(), fixtures().join("baseline"));
        report(&Inputs {
            manifest: &manifest,
            logs: &logs,
            baseline: baseline.then_some(base.as_path()),
            reference: None,
            commit: "fixture",
            smoke: false,
        })
    }

    /// A baseline folder that isn't there, holds none of the runs' rounds, or holds one whose log changed after
    /// it completed fails the report: its column would read "none" as if no baseline had been asked for.
    #[test]
    fn a_baseline_that_does_not_read_fails_the_report() {
        let (manifest, logs) = (manifest(), fixtures());
        let failures = |baseline: &Path| {
            let inputs = Inputs {
                manifest: &manifest,
                logs: &logs,
                baseline: Some(baseline),
                reference: None,
                commit: "fixture",
                smoke: false,
            };
            report(&inputs).1.into_iter().filter(|why| why.contains("baseline")).collect::<Vec<_>>()
        };
        assert!(failures(&logs.join("baseline")).is_empty(), "the fixture's reads");

        let dir = std::env::temp_dir().join(format!("sapphire_scale_unread_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let gone = failures(&dir);
        assert!(matches!(&gone[..], [why] if why.starts_with("cannot read the baseline")), "{gone:?}");

        std::fs::create_dir(&dir).unwrap();
        let empty = failures(&dir);
        assert!(matches!(&empty[..], [why] if why.contains("holds no round")), "{empty:?}");

        // One round that reads, and one whose log isn't the one its status sealed.
        let name = |round: u32| format!("tour.desktop-low.r{round}");
        let log = std::fs::read(logs.join("baseline").join(format!("{}.log", name(1)))).unwrap();
        for round in [1, 2] {
            std::fs::write(dir.join(format!("{}.log", name(round))), &log).unwrap();
        }
        Status {
            exit: Some(0),
            timed_out: false,
            seconds: 1.0,
            load: None,
            load_end: None,
            opened: true,
            command: String::new(),
        }
        .write_result(&dir, &name(2))
        .unwrap();
        std::fs::write(dir.join(format!("{}.log", name(2))), &log[..log.len() / 2]).unwrap();
        let changed = failures(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(&changed[..], [why] if why.contains(&name(2))), "{changed:?}");
    }

    /// A run's rounds from each round's log text, the first round 1.
    pub(super) fn rounds(logs: &[&str]) -> Rounds {
        Rounds {
            rounds: (1..)
                .zip(logs)
                .map(|(round, text)| Round {
                    round,
                    log: Log::parse(text),
                    busy: None,
                    end_load: None,
                    trace: None,
                })
                .collect(),
        }
    }

    #[test]
    fn large_shares_compare_without_wrapping() {
        let mut batch = manifest();
        let tier = &batch.tiers[0];
        let run = &mut batch.runs[0];
        run.share = Some(crate::scale::manifest::Share {
            of: "pixels".into(),
            row: 50.0,
            part: "pixels".into(),
            whole: None,
            cap: [(tier.name.clone(), 1 << 32)].into(),
        });
        for [a, b] in [[1 << 32, 1 << 31], [1 << 31, 1 << 32]] {
            let readings =
                Rounds { rounds: vec![counted_round(1, "pixels", a), counted_round(2, "pixels", b)] };
            assert_eq!(share_of(run, tier, &[], Some(&("walk", readings))).unwrap().0, 50.0);
        }
    }

    /// A count row's log line in `phase`, as the sandbox writes it.
    fn count_line(phase: &str, row: &str, [p50, p95, worst]: [u64; 3], budget: Option<u64>) -> String {
        let budget = budget.map_or_else(|| "None".to_owned(), |budget| format!("Some({budget})"));
        format!(
            "2026-11-15T10:00:00.000000Z  INFO sapphire::sandbox: count row phase=\"{phase}\" row=\"{row}\" \
             frames=100 p50={p50} p95={p95} worst={worst} total=1000 worst_tick=0 worst_walked_m=\"1.0\" \
             budget={budget} over_p50=false over_worst=false"
        )
    }

    /// F5's main-depth share reads as every frame, none, or a mix (M6 B9), so a prepass arm that fell back on some
    /// frames can't pass for a clean one.
    #[test]
    fn the_main_depth_share_names_a_mix() {
        assert_eq!(main_depth_share(100.0), "every frame");
        assert_eq!(main_depth_share(0.0), "no frame");
        assert_eq!(main_depth_share(99.5), "99.5% of frames: a mix");
    }

    /// M6's probes (M6 B9) report under their own title with no verdicts, since they serve no exit test, and say
    /// which packages each run settles: in a table of their own and under each run's heading.
    #[test]
    fn the_probes_report_what_each_run_settles_and_no_verdicts() {
        let probes = ScaleBench::parse(include_str!("../../../../bench/probes.ron")).unwrap();
        let empty = std::env::temp_dir().join(format!("testkit_probes_report_{}", std::process::id()));
        let (text, failures) = report(&Inputs {
            manifest: &probes,
            logs: &empty,
            baseline: None,
            reference: None,
            commit: "c",
            smoke: false,
        });
        assert!(text.starts_with("# M6's probes: c\n"), "{text}");
        assert!(!text.contains("## Verdicts"), "no exit test is served");
        assert!(text.contains("## What each run settles"));
        assert!(text.contains("| P1 | `pk-terms`, `df-terms`, `pk-switches`, `df-switches`, `received-slots`, `received-slots-party` |"), "{text}");
        assert!(text.contains("### df-terms: the district's fight on Desktop-High"));
        assert!(text.contains("Settles P1, P2, P4, P5, K3, K4.\n"));
        assert!(failures.is_empty(), "nothing run is nothing failed: {failures:?}");
        // The batch keeps its title and its verdicts.
        let (batch, _) = generate(false);
        assert!(batch.starts_with("# Benches at scale: fixture\n") && batch.contains("## Verdicts"));
    }

    /// §3.4's draw budget is on the main view's calls after culling (m5-plan §3), and a counting walk's table
    /// leads with it as a measured walk's does; the frame's calls stand beside it with none.
    #[test]
    fn the_draw_budget_is_the_main_views_calls() {
        let (text, _) = generate(false);
        assert!(
            text.contains("the main view's draw calls after culling (a run of equal draws is one call)"),
            "the header says which row: {text}"
        );
        // A phone's counting walk, by the paused batch's main pass on Mobile-High.
        let log = [
            count_line("drawn", "draw calls", [2_482, 4_229, 5_400], None),
            count_line("drawn", "main draws", [1_090, 1_965, 2_299], Some(700)),
        ]
        .join("\n");
        assert_eq!(budgeted_counts(&rounds(&[&log])), ["main draws"]);
    }

    /// The effects' pixels (M6 B5) join a run's counts table where a round counted them, as a fight with its cues
    /// does, and stay out of a walk's, which plays none.
    #[test]
    fn the_effects_pixels_show_where_a_round_counted_them() {
        let manifest = manifest();
        let run = manifest.runs.iter().find(|run| run.read.contains(&Read::Counts)).expect("a run of counts");
        let table = |log: &str| {
            let mut out = String::new();
            section(&mut out, &mut Vec::new(), &manifest, run, &manifest.tiers[0], &rounds(&[log]), None);
            out.lines().find(|line| line.starts_with("| Effect pixels |")).map(str::to_owned)
        };
        let fight = count_line("cpu", "effect pixels", [4_100, 61_000, 240_000], None);
        let line = table(&fight).expect("a fight's effects counted");
        assert!(line.contains("4,100 / 61,000 / 240,000"), "{line}");
        let walk = "2026-11-15T10:00:00.000000Z  INFO sapphire::sandbox: count row not exercised phase=\"cpu\" \
                    row=\"effect pixels\"";
        assert_eq!(table(walk), None, "a walk's none");
        assert_eq!(table(""), None, "nor a log from before them");
    }

    /// Exit test 2's rows, the 30-frame line and the trips read a timed walk's cold lap as well as its warm one:
    /// the cold lap, where every surface comes into view from its tail, was dropped for the warm lap after it.
    #[test]
    fn a_timed_walks_streaming_and_trips_read_both_laps() {
        let manifest = manifest();
        let (run, tier) = (&manifest.runs[0], &manifest.tiers[0]);
        assert!(run.read.contains(&Read::Streaming), "the fixture's tour reads streaming");
        let log = [
            count_line("first", "worst texture debt frames", [3, 20, 45], None),
            count_line("cpu", "worst texture debt frames", [0, 1, 2], None),
            "2026-11-15T10:00:00.000000Z  INFO sapphire::sandbox: zone trip, from its exit phase=\"first\" \
             covered=\"3 frames 40.0 ms\" frame_p99_us=900.0"
                .to_owned(),
        ]
        .join("\n");
        let mut walk = rounds(&[&log]);
        walk.rounds[0].trace =
            Some("phase,frame,worst_texture_debt\nfirst,0,50\nfirst,1,50\ncpu,0,1\ncpu,1,1\n".into());
        let mut out = String::new();
        section(&mut out, &mut Vec::new(), &manifest, run, tier, &walk, None);
        let line = out.lines().find(|line| line.starts_with("| Worst texture debt frames |")).expect(&out);
        assert!(line.contains("3 / 20 / 45") && line.contains("0 / 1 / 2"), "both laps: {line}");
        assert!(out.contains("**50 frames**") && out.contains("cold lap"), "the 30-frame line's lap: {out}");
        let mut trips_text = String::new();
        trips(&mut trips_text, &walk);
        assert!(trips_text.contains("cold lap r1 trip 0: covered 3 frames 40.0 ms"), "{trips_text}");
    }

    /// The trace's column is each frame's longest debt, not a surface's wait: its worst bounds every surface's
    /// wait, and its 99th percentile of frames bounds nothing. The bound is the worst; the percentile stands
    /// beside it, named as the frames'.
    #[test]
    fn the_30_frame_line_bounds_by_the_columns_worst() {
        let manifest = manifest();
        let (run, tier) = (&manifest.runs[0], &manifest.tiers[0]);
        let mut trace = "phase,frame,worst_texture_debt\n".to_owned();
        for frame in 0..199 {
            let _ = writeln!(trace, "cpu,{frame},5");
        }
        trace.push_str("cpu,199,60\nfirst,0,4\n");
        let mut walk = rounds(&[&count_line("cpu", "worst texture debt frames", [0, 1, 2], None)]);
        walk.rounds[0].trace = Some(trace);
        let mut out = String::new();
        section(&mut out, &mut Vec::new(), &manifest, run, tier, &walk, None);
        let line = out.lines().find(|line| line.contains("within 30 frames (exit test 2")).expect(&out);
        assert!(line.contains("**60 frames**, over 30"), "the column's worst is the bound: {line}");
        assert!(line.contains("the frames' 99th percentile 5"), "the percentile beside it, named: {line}");
        assert!(line.contains("warm lap"), "the worse lap: {line}");
    }

    /// The streaming section shows each round's arrivals held to their bound beside the waits (M5 Z2), bold above
    /// 0, and "not printed" for a reasons line from before the field.
    #[test]
    fn the_waits_show_the_arrivals_held_to_their_bound() {
        let manifest = manifest();
        let (run, tier) = (&manifest.runs[0], &manifest.tiers[0]);
        let line = |phase: &str, held: &str| {
            format!(
                "x INFO sapphire::sandbox: texture wait reasons decode=1 phase=\"{phase}\" tails_over_pool=0 \
                 arrived_at_update=41{held}\n"
            )
        };
        let walk = rounds(&[
            &format!(
                "{}{}",
                line("first", " arrival_held_to_bound=0"),
                line("cpu", " arrival_held_to_bound=1")
            ),
            &line("first", ""),
        ]);
        let mut out = String::new();
        section(&mut out, &mut Vec::new(), &manifest, run, tier, &walk, None);
        let held = out.lines().find(|line| line.contains("Arrivals held to their bound")).expect(&out);
        assert!(held.ends_with("r1 cpu **1**, r1 first 0, r2 first not printed."), "{held}");
    }

    /// A timed walk's counts move between rounds; a row over its budget in any round stays marked, with how far
    /// in the round that went furthest, and the header doesn't claim every count reads the same.
    #[test]
    fn a_count_that_differs_between_rounds_keeps_its_over_budget_mark() {
        let counted =
            |p50, worst| Counted { p50, p95: p50, worst, total: None, walked_dm: None, budget: Some(700) };
        let (text, over) =
            count_text(&CountCell::Differs(vec![(1, counted(650, 690)), (2, counted(660, 900))]));
        assert!(text.contains("r2 660 / 660 / **900**"), "the round over is bold: {text}");
        assert!(text.contains("[700]"), "the budget is shown: {text}");
        assert_eq!(over, "worst ×1.29 (r2)", "how far, and in which round");
        let (header, _) = generate(false);
        assert!(!header.contains("each count the same in every round"), "{header}");
        assert!(header.contains("A counting run reads the same counts in every round"), "{header}");
    }

    /// The GPU frame's timestamps leave out the streamer's copies; the report says so and prints the wait past
    /// the GPU frame on frames that raised a level against frames that raised none, which is where a copy's cost
    /// would show.
    #[test]
    fn the_gpu_table_says_it_leaves_out_the_streamers_copies() {
        let manifest = manifest();
        let (run, tier) = (&manifest.runs[0], &manifest.tiers[0]);
        assert!(run.read.contains(&Read::Gpu), "the fixture's tour reads the GPU");
        let mut walk = rounds(&[""]);
        walk.rounds[0].trace = Some(
            "phase,frame,wait,gpu_span,levels_raised\ngpu,0,1000,400,2\ngpu,1,1000,400,1\ngpu,2,1100,400,1\n\
             gpu,3,900,400,0\ngpu,4,900,400,0\ngpu,5,950,400,0\ncpu,0,5000,0,9\n"
                .into(),
        );
        let mut out = String::new();
        section(&mut out, &mut Vec::new(), &manifest, run, tier, &walk, None);
        let line = out.lines().find(|line| line.contains("streamer's copies")).expect(&out);
        assert!(line.contains("raised a level: p50 600 / p95 600 µs (3 frames)"), "{line}");
        assert!(line.contains("raised none: p50 500 / p95 500 µs (3 frames)"), "{line}");
    }

    /// B4's baseline drew the phones at their scenes' size; the report says so once, beside a baseline.
    #[test]
    fn a_baseline_says_the_phones_were_drawn_at_their_scenes_size() {
        let (with, _) = generate(true);
        assert_eq!(with.matches("Mobile-High at 1600x740 and Mobile-Low at 1280x590").count(), 1, "{with}");
        let (without, _) = generate(false);
        assert!(!without.contains("1600x740"), "no baseline, no note");
    }

    #[test]
    fn a_row_over_budget_is_marked_with_how_far() {
        let (text, _) = generate(true);
        // Desktop-Low's GPU frame: round 1's p95 15.20 against 14, the lesser of the rounds', with round 1's own
        // p50 and worst frame (M6 B1).
        let line = text.lines().find(|line| line.starts_with("| Gpu frame |")).expect(&text);
        assert!(line.contains("| 8.400 / **15.20** / **85.00** @ 312.0 [14] (r1) |"), "{line}");
        assert!(line.contains("p95 ×1.09, worst ×6.07"), "{line}");
        // The baseline beside it.
        assert!(line.contains("| 7.900 / 11.67 / **55.73** @ 312.0 [14] (r1) |"), "{line}");
        // Each statistic's least over the rounds, round 2's p50 and worst beside round 1's p95: a diagnostic,
        // unmarked, since no round read that frame.
        assert!(line.ends_with("| 8.021 / 15.20 / 79.97 @ 312.0 [14] |"), "{line}");
        let calls = text.lines().find(|line| line.starts_with("| Draw calls |")).unwrap();
        assert!(calls.contains("**7,135**") && calls.contains("p95 ×2.85"), "{calls}");
    }

    #[test]
    fn resident_meshes_stay_separate_from_the_pool_and_the_asset_total() {
        let log = include_str!("fixtures/tour.desktop-low.r1.log");
        let with_meshes = log
            .lines()
            .map(|line| {
                let values = if line.contains("phase=\"cpu\"") { "4/55@1/6" } else { "1/22@1/3" };
                line.replace("mesh_pool_mib=", &format!("resident_meshes_mib={values} mesh_pool_mib="))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let mut out = String::new();
        memory_table(&mut out, &manifest().tiers[0], &rounds(&[&with_meshes]), Some(&rounds(&[log])), "base");
        assert!(
            out.contains(
                "| Meshes resident in the asset server | 1.0 / 22.0 / 3.0 | 4.0 / 55.0 / 6.0 | missing |"
            ),
            "{out}"
        );
        assert!(out.contains("| Mesh pool | 91.9 / 91.9 / 91.9 |"), "{out}");
        assert!(out.contains("| Asset server, all | 2687.2 / 2687.2 / 2687.2 |"), "{out}");
    }

    #[test]
    fn a_missing_row_is_reported_not_zero() {
        let (text, _) = generate(true);
        let line = text.lines().find(|line| line.starts_with("| Skinned vertices |")).unwrap();
        assert!(line.contains("| missing |"), "{line}");
        let simulation = text.lines().find(|line| line.starts_with("| Simulation |")).unwrap();
        assert!(simulation.contains("not exercised"), "{simulation}");
        assert!(text.contains("**Not run yet**, units by run: "), "the units with no log are counted");
    }

    #[test]
    fn missing_counts_differ_from_measured_and_unexercised_even_outside_the_table() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let run = batch.run("counted-night").unwrap();
        let line = count_line("drawn", "another count", [1, 2, 3], None);
        let absent = "x INFO sapphire::sandbox: count row not exercised phase=drawn row=\"another count\"";
        for (logs, expected) in [
            (vec![line.as_str()], false),
            (vec![line.as_str(), ""], true),
            (vec!["", absent], true),
            (vec![absent, line.as_str()], true),
            (vec![absent, absent], false),
        ] {
            let mut failures = Vec::new();
            rounds(&logs).check_counts(&mut String::new(), &mut failures, run, &batch.tiers[0], "dry");
            assert_eq!(!failures.is_empty(), expected, "{logs:?}");
        }
    }

    #[test]
    fn counts_that_move_between_rounds_are_shown_and_fail_where_they_must_be_exact() {
        let (text, failures) = generate(false);
        let line = text.lines().find(|line| line.starts_with("| Triangles |")).unwrap();
        assert!(line.contains("differs between rounds: r1 7,275,723"), "{line}");
        assert!(
            failures.iter().any(
                |failure| failure.contains("counted on desktop-low") && failure.contains("\"triangles\"")
            ),
            "{failures:?}"
        );
        assert!(
            !failures.iter().any(|failure| failure.contains("tour on")),
            "a timed run's counts are marked only"
        );
    }

    #[test]
    fn a_stand_in_says_it_isnt_the_row_and_a_running_day_checks_its_hours() {
        let (text, failures) = generate(false);
        assert!(
            text.contains("**A stand-in, not measured as written:** a party of three kinds against twelve")
        );
        assert!(
            text.contains("each phase's first frame at hour cpu 19.7667, first 19.7667, gpu 19.7667"),
            "{text}"
        );
        assert!(!failures.iter().any(|failure| failure.contains("different hours")), "{failures:?}");
        assert!(
            text.contains("the `frame thread loads` row"),
            "the frame thread's loads are read from their row"
        );
        // The fixture's warm lap reads 41 frames and its cold lap 90: the bound is the cold lap's (M5 Z3, F3).
        assert!(text.contains("90 frames**, over 30"), "the debt bound from the trace: {text}");
        assert!(text.contains("on the cold lap, the worse"), "the lap is named: {text}");
    }

    /// A counting walk is one phase, so a day running over it has no second start to hold to the first. A run of
    /// three phases still fails when they start apart, or say no hour.
    #[test]
    fn a_running_day_holds_only_runs_of_more_than_one_phase() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let read = |name: &str, log: &str| {
            let run = batch.run(name).unwrap();
            let on = |tier: &&Tier| run.tiers.is_empty() || run.tiers.contains(&tier.name);
            let tier = batch.tiers.iter().find(on).unwrap();
            assert!(run.day_on(&tier.name, None), "{name}'s day runs");
            let (mut out, mut failures) = (String::new(), Vec::new());
            day_check(&mut out, &mut failures, run, tier, &rounds(&[log]), "");
            failures
        };
        let walk = "x INFO sapphire::sandbox: zone walk frames=8300 requested=8300 laps=1 steps=8300 drawn=1186 \
                    first_use=0 rebuilt=0 frame_thread=0 frame_waits=0\n";
        assert_eq!(read("device-nature", walk), Vec::<String>::new());

        let phases = |hours: [&str; 3]| -> String {
            ["first", "cpu", "gpu"]
                .into_iter()
                .zip(hours)
                .map(|(phase, hour)| {
                    format!(
                        "x INFO sapphire::sandbox: fight pipelines phase=\"{phase}\" first_use=0 rebuilt=0 \
                         frame_thread=0 frame_waits=0{hour}\n"
                    )
                })
                .collect()
        };
        let (dusk, night) = (" first_hour=19.7500", " first_hour=20.5000");
        assert!(read("exit-walk", &phases([dusk; 3])).is_empty());
        assert_eq!(read("exit-walk", &phases([dusk, dusk, night])).len(), 1);
        assert_eq!(read("exit-walk", &phases([""; 3])).len(), 1);
    }

    /// A fight round's log (M6 B1): its CPU and GPU frames and its GPU reading, `lock` as the bench prints it
    /// (`-` for too few slow frames) or `None` for a log with no reading.
    fn fight_round(cpu_p95: f64, gpu: [f64; 3], lock: Option<(&str, u32)>) -> String {
        let row = |phase: &str, row: &str, [p50, p95, worst]: [f64; 3], budget: u32| {
            format!(
                "x INFO sapphire::sandbox: fight row phase=\"{phase}\" row=\"{row}\" samples=100 p50_us={p50:.1} \
                 p95_us={p95:.1} p99_us={worst:.1} worst_us={worst:.1} worst_tick=1 budget_us=Some({budget}) \
                 proposed_us=None over_p50=false over_worst=false\n"
            )
        };
        let reading = lock.map_or_else(String::new, |(lock, slow)| {
            format!(
                "x INFO sapphire::sandbox: fight gpu reading phase=\"gpu\" backend=\"metal\" overlaps=true \
                 timed_frames=1000 no_upload_frames=800 in_flight_pct=20.0 taa_slow_in_flight_pct=0.0 \
                 taa_slow_no_upload_pct=0.0 post_slow_in_flight_pct=0.0 post_slow_no_upload_pct=0.0 \
                 slow_frames={slow} lock={lock} lock_period_us=16667.0\n"
            )
        });
        format!(
            "{}{}{reading}",
            row("cpu", "cpu frame", [500.0, cpu_p95, 2_000.0], 22_000),
            row("gpu", "gpu frame", gpu, 26_000)
        )
    }

    /// The lock's floor is about 1/√N for N slow frames, and its chance with no lock is Rayleigh's: near
    /// e^(−N·lock²), 1 at no lock, and small far above the floor. A round is void under a chance of 0.01 (M6 B0),
    /// and at 0.10 where its log has no slow-frame count.
    #[test]
    fn a_lock_reads_beside_its_floor_and_its_chance() {
        let lock = |lock, slow_frames| Lock { lock, slow_frames };
        assert_eq!(lock(0.05, 100).floor(), Some(0.1));
        assert_eq!(lock(0.05, 0).floor(), None, "a log from before the slow frames were printed");
        assert!((lock(0.0, 100).chance().unwrap() - 1.0).abs() < 1e-9);
        // Desktop-High's district-fight at f4efa213e: round 2 valid at 0.094, round 1 void at 0.205, 154 slow
        // frames each.
        let valid = lock(0.094, 154).chance().unwrap();
        assert!((valid - (-154.0 * 0.094_f64.powi(2)).exp()).abs() < 0.01, "{valid}");
        assert!(lock(0.205, 154).chance().unwrap() < 0.002);
        // A phone's short unit: 0.126 over 120 frames, which chance reads one time in seven, is valid; so is 0.15
        // over 80 frames, the fixed rule's void, read by chance one time in six.
        let phone = lock(0.126, 120);
        assert!(!phone.void() && (0.14..0.16).contains(&phone.chance().unwrap()));
        assert!(!lock(0.15, 80).void() && lock(0.15, 80).chance().unwrap() > 0.1);
        // A long unit: 0.10 over 600 frames is a lock chance reads under one time in a hundred, void.
        assert!(lock(0.10, 600).void() && lock(0.10, 600).chance().unwrap() < 0.01);
        assert!(!lock(0.08, 600).void());
        // With no slow-frame count, a log from before M5 Z2, the fixed rule: void at 0.10.
        assert!(!lock(0.099, 0).void() && lock(0.10, 0).void());
        assert_eq!(
            lock(0.205, 154).describe(),
            "0.205 (floor 0.081 for 154 slow frames, chance 0.001 with no lock)"
        );
    }

    /// Each timed run's rounds table has a row a round (M6 B1): its lock, the lock's floor and chance, a void
    /// round marked and its GPU frame withheld, a lock too few frames read and a log with no reading said so.
    #[test]
    fn the_rounds_table_has_a_row_a_round_with_its_lock() {
        let fight = rounds(&[
            &fight_round(1_400.0, [3_000.0, 13_010.0, 14_000.0], Some(("0.205", 154))),
            &fight_round(1_450.0, [3_100.0, 12_030.0, 13_360.0], Some(("0.094", 154))),
            &fight_round(1_450.0, [3_100.0, 12_500.0, 13_360.0], Some(("-", 12))),
            &fight_round(1_450.0, [3_100.0, 12_500.0, 13_360.0], None),
        ]);
        let mut out = String::new();
        rounds_table(&mut out, &fight);
        let lines: Vec<&str> = out.lines().filter(|line| line.starts_with("| r")).collect();
        assert_eq!(
            lines,
            [
                "| r1 **void** | 0.205 | 0.081 (154 slow frames) | 0.001 | void |",
                "| r2 | 0.094 | 0.081 (154 slow frames) | 0.26 | 3.100 / 12.03 / 13.36 [26] |",
                "| r3 | not read (12 slow frames, too few) |  |  | 3.100 / 12.50 / 13.36 [26] |",
                "| r4 | not logged |  |  | 3.100 / 12.50 / 13.36 [26] |",
            ],
            "{out}"
        );
        let mut note = String::new();
        locks_note(&mut note, &fight, "Desktop-High on");
        assert!(note.starts_with("Desktop-High on's rounds: r1 **void** lock 0.205 (floor 0.081"), "{note}");
        assert!(note.contains("r3 lock not read (12 slow frames, too few); r4 lock not logged."), "{note}");
    }

    /// A void round's GPU figures are no figure a verdict could rest on (M6 B1): a GPU row reads the valid round,
    /// whole, and the least of every round, which takes the void round's lesser p95, shows beside it only as the
    /// diagnostic. A CPU row reads every round, the display's lock voiding none. Mobile-Low's district-fight at
    /// f4efa213e: round 1 valid at 3.65 ms, round 2 at 3.63 made void here by a lock of 0.260, one chance can't
    /// read. The real round 2 (0.126 over 75 slow frames) was void by M5's fixed rule and is valid by M6 B0's.
    #[test]
    fn a_void_round_shows_only_in_the_diagnostic() {
        let fight = rounds(&[
            &fight_round(1_480.0, [2_900.0, 3_650.0, 4_100.0], Some(("0.041", 160))),
            &fight_round(1_470.0, [2_950.0, 3_631.0, 3_900.0], Some(("0.260", 120))),
        ]);
        let table = |phase: &str| {
            let mut out = String::new();
            timed_table(&mut out, &fight, None, "baseline", phase, |_| true);
            out
        };
        let gpu = table("gpu");
        let frame = gpu.lines().find(|line| line.starts_with("| Gpu frame |")).expect(&gpu);
        assert_eq!(
            frame,
            "| Gpu frame | 2.900 / 3.650 / 4.100 [26] (r1) | every frame, as read | none |  | 2.900 / 3.631 / 3.900 \
             [26] |",
            "the valid round read, the void round's 3.63 only as the diagnostic"
        );
        assert!(gpu.contains("| The least of every round (diagnostic) |"), "{gpu}");
        let cpu = table("cpu");
        let frame = cpu.lines().find(|line| line.starts_with("| Cpu frame |")).expect(&cpu);
        assert_eq!(
            frame, "| Cpu frame | 0.500 / 1.470 / 2.000 [22] (r2) | none |  |  |",
            "the void round read on the CPU, and the least of every round no other frame"
        );
        // Every round void: no figure, and the diagnostic still shown.
        let void = rounds(&[&fight_round(1_480.0, [2_900.0, 3_650.0, 4_100.0], Some(("0.300", 160)))]);
        assert!(matches!(void.judged("gpu", "gpu frame"), TimedCell::Void));
        assert!(matches!(void.judged("cpu", "cpu frame"), TimedCell::Round(1, _)));
        assert_eq!(pair_cell(&void, "gpu frame"), "every round void");
        assert_eq!(pair_cell(&fight, "gpu frame"), "2.900 / 3.650 (r1)");
    }

    /// A GPU row's line in an overlapping round: every frame's figures, and a pass row's on the frames with no
    /// upload in flight beside them.
    fn overlapped_line(
        row: &str,
        [p50, p95, worst]: [f64; 3],
        quiet: Option<[f64; 2]>,
        budget: u32,
    ) -> String {
        let mut line = format!(
            "x INFO sapphire::sandbox: fight row phase=\"gpu\" row=\"{row}\" samples=1000 p50_us={p50:.1} \
             p95_us={p95:.1} p99_us={worst:.1} worst_us={worst:.1} worst_tick=1 budget_us=Some({budget}) \
             proposed_us=None over_p50=false over_worst=false\n"
        );
        if let Some([p50, p95]) = quiet {
            let _ = writeln!(
                line,
                "x INFO sapphire::sandbox: fight row no upload phase=\"gpu\" row=\"{row}\" samples=600 \
                 p50_us={p50:.1} p95_us={p95:.1} p99_us={p95:.1}"
            );
        }
        line
    }

    /// Two Metal rounds where a pass row's every-frame figures and its frames with no upload in flight differ
    /// (B1's review): the verdict reads the least no-upload p95 of the valid rounds, round 2's, while the
    /// every-frame figure is least in round 1. The table prints both, each round named, and marks only the one
    /// the verdict reads, so a pass on round 2's figure never shows as round 1's figure over its budget.
    #[test]
    fn a_pass_rows_table_prints_the_figure_its_verdict_reads() {
        let reading = "x INFO sapphire::sandbox: fight gpu reading phase=\"gpu\" backend=\"metal\" overlaps=true \
                       timed_frames=1000 no_upload_frames=600 in_flight_pct=40.0 taa_slow_in_flight_pct=0.0 \
                       taa_slow_no_upload_pct=0.0 post_slow_in_flight_pct=0.0 post_slow_no_upload_pct=0.0 \
                       slow_frames=90 lock=0.050 lock_period_us=16667.0\n";
        let round = |main: [f64; 3], quiet: [f64; 2]| {
            [
                overlapped_line("gpu frame", [9_000.0, 10_000.0, 12_000.0], None, 14_000),
                overlapped_line(
                    "gpu prepasses",
                    [1_600.0, 1_700.0, 2_000.0],
                    Some([1_400.0, 1_450.0]),
                    1_500,
                ),
                overlapped_line("gpu main", main, Some(quiet), 4_900),
                reading.to_owned(),
            ]
            .concat()
        };
        let fight = |second_quiet: [f64; 2]| {
            rounds(&[
                &round([4_000.0, 5_100.0, 6_000.0], [3_900.0, 4_950.0]),
                &round([4_100.0, 5_300.0, 6_500.0], second_quiet),
            ])
        };
        let table = |fight: &Rounds| {
            let mut out = String::new();
            timed_table(&mut out, fight, None, "baseline", "gpu", |_| true);
            out
        };
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        // These rounds log only the rows the test is about, not the ones the batch's fight must exercise.
        let run =
            &Run { exercised: Vec::new(), ..manifest.run("district-fight").expect("the fight").clone() };
        let tier = manifest.tier("desktop-low").expect("a tier").clone();
        let judge = |fight: &Rounds| verdict::judge(1, run, "district-fight", &tier, fight);

        // Round 2 reads 4.70 ms with no upload in flight: the verdict passes there, and the table says so.
        let passes = fight([3_800.0, 4_700.0]);
        let out = table(&passes);
        assert!(
            out.contains("| Row | Read | The verdict reads: no upload in flight | baseline | Over |"),
            "{out}"
        );
        let line = |out: &str, row: &str| {
            out.lines().find(|line| line.starts_with(&format!("| {row} |"))).expect(out).to_owned()
        };
        assert_eq!(
            line(&out, "Gpu main"),
            "| Gpu main | 4.000 / 5.100 / 6.000 [4.9] (r1) | 3.800 / 4.700 [4.9] (r2, 600 frames) | none |  |  |",
            "every frame unmarked, the round the verdict reads beside it: {out}"
        );
        assert_eq!(
            line(&out, "Gpu frame"),
            "| Gpu frame | 9.000 / 10.00 / 12.00 [14] (r1) | every frame, as read | none |  |  |"
        );
        assert!(
            line(&out, "Gpu prepasses")
                .contains("| 1.600 / 1.700 / 2.000 [1.5] (r1) | read as one: Gpu depth only |"),
            "{out}"
        );
        let findings = judge(&passes);
        assert!(findings.failed.is_empty(), "{findings:?}");

        // Round 2 over its budget too: the verdict fails on round 1's 4.95, the figure the table marks.
        let fails = fight([3_950.0, 5_000.0]);
        let out = table(&fails);
        assert!(
            line(&out, "Gpu main")
                .contains("| 3.900 / **4.950** [4.9] (r1, 600 frames) | none | p95 ×1.01 |"),
            "{out}"
        );
        assert_eq!(
            judge(&fails).failed,
            ["district-fight gpu main (no upload in flight) p95 4.950 ms over 4.900 ms"]
        );
        // A baseline beside it marks as its own table would: a pass row's every-frame figure unmarked there too.
        let mut out = String::new();
        timed_table(&mut out, &passes, Some(&fails), "baseline", "gpu", |_| true);
        assert!(
            line(&out, "Gpu main")
                .contains("| 3.800 / 4.700 [4.9] (r2, 600 frames) | 4.000 / 5.100 / 6.000 [4.9] (r1) |"),
            "{out}"
        );

        // Where the passes don't overlap, the table is as it was: one figure, marked, and its verdict on it.
        let apart = rounds(&[&round([4_000.0, 5_100.0, 6_000.0], [3_900.0, 4_700.0])
            .replace("overlaps=true", "overlaps=false")]);
        let out = table(&apart);
        assert!(out.contains("| Row | Read | baseline | Over |"), "{out}");
        assert!(
            line(&out, "Gpu main")
                .starts_with("| Gpu main | 4.000 / **5.100** / **6.000** [4.9] (r1) | none |"),
            "{out}"
        );
    }

    /// A serial run on Metal (`--serial-passes`, M6 B2) logs that its passes don't overlap (fixed after B2's
    /// review): each pass row is then judged on every frame, its frames with no upload in flight read by nothing,
    /// and the prepasses and shadows apart, `gpu depth only` not judged; its GPU table has no verdict column, and
    /// prints the depth-only row unmarked though it is over its budget (the backfill fix's review).
    #[test]
    fn a_serial_run_is_judged_on_every_frame_and_its_depth_rows_apart() {
        let serial = [
            overlapped_line("gpu frame", [9_000.0, 10_000.0, 12_000.0], None, 14_000),
            overlapped_line("gpu prepasses", [1_600.0, 1_700.0, 2_000.0], Some([1_300.0, 1_400.0]), 1_500),
            overlapped_line("gpu shadows", [900.0, 1_000.0, 1_500.0], Some([800.0, 900.0]), 2_000),
            overlapped_line("gpu depth only", [2_500.0, 3_700.0, 4_200.0], Some([2_100.0, 2_300.0]), 3_500),
            overlapped_line("gpu main", [4_000.0, 5_100.0, 6_000.0], Some([3_900.0, 4_700.0]), 4_900),
            "x INFO sapphire::sandbox: fight gpu reading phase=\"gpu\" backend=\"metal\" overlaps=false \
             timed_frames=1000 no_upload_frames=600 in_flight_pct=40.0 taa_slow_in_flight_pct=0.0 \
             taa_slow_no_upload_pct=0.0 post_slow_in_flight_pct=0.0 post_slow_no_upload_pct=0.0 slow_frames=90 \
             lock=0.050 lock_period_us=16667.0\n"
                .to_owned(),
        ]
        .concat();
        let fight = rounds(&[&serial]);
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        // These rounds log only the rows the test is about, not the ones the batch's fight must exercise.
        let run =
            &Run { exercised: Vec::new(), ..manifest.run("district-fight").expect("the fight").clone() };
        let tier = manifest.tier("desktop-low").expect("a tier").clone();
        let findings = verdict::judge(1, run, "district-fight", &tier, &fight);
        assert_eq!(
            findings.failed,
            [
                "district-fight gpu prepasses p95 1.700 ms over 1.500 ms",
                "district-fight gpu main p95 5.100 ms over 4.900 ms"
            ],
            "every frame's p95, the prepasses apart from the shadows"
        );
        assert_eq!(findings.judged, 4, "the frame, the prepasses, the shadows and main: {findings:?}");
        let mut out = String::new();
        timed_table(&mut out, &fight, None, "baseline", "gpu", |_| true);
        assert!(out.contains("| Row | Read | baseline | Over |") && !out.contains("no upload"), "{out}");
        assert!(
            out.contains(
                "| Gpu depth only | 2.500 / 3.700 / 4.200 [3.5] (r1); not judged: Gpu prepasses and Gpu shadows \
                 are judged apart | none |  |  |"
            ),
            "over its budget, unmarked, as no verdict reads it: {out}"
        );
        assert!(
            out.contains("| Gpu prepasses | **1.600** / **1.700** / **2.000** [1.5] (r1) | none | p50"),
            "{out}"
        );
    }

    #[test]
    fn a_missing_timestamp_omits_only_its_own_frame() {
        let trace = "phase,wait,gpu_span,levels_raised\ngpu,100,90,1\ngpu,200,180,0\ngpu,300,270,1\n";
        for (span, raised, other) in
            [("90", "p50 30", "p50 20"), ("180", "p50 10", "no frames"), ("270", "p50 10", "p50 20")]
        {
            let mut run = rounds(&[""]);
            run.rounds[0].trace = Some(trace.replace(&format!(",{span},"), ",,"));
            let mut text = String::new();
            copies_note(&mut text, &run);
            assert!(text.contains(&format!("raised a level: {raised}")), "{text}");
            assert!(text.contains(&format!("raised none: {other}")), "{text}");
            assert!(text.contains("Omitted 1 incomplete GPU"), "{text}");
        }
    }

    /// The streamer's copies note pools the valid rounds' traces alone (B1's review), as the GPU tables read them.
    #[test]
    fn the_copies_note_leaves_out_a_void_rounds_trace() {
        let trace = |wait: u32| {
            format!("phase,frame,wait,gpu_span,levels_raised\ngpu,0,{wait},400,1\ngpu,1,{wait},400,0\n")
        };
        let mut fight = rounds(&[
            &fight_round(1_400.0, [3_000.0, 12_000.0, 13_000.0], Some(("0.300", 154))),
            &fight_round(1_400.0, [3_000.0, 12_000.0, 13_000.0], Some(("0.050", 154))),
        ]);
        fight.rounds[0].trace = Some(trace(9_000));
        fight.rounds[1].trace = Some(trace(1_000));
        let mut out = String::new();
        copies_note(&mut out, &fight);
        assert!(
            out.contains("raised a level: p50 600 / p95 600 µs (1 frames)"),
            "the void round's 8,600 µs left out: {out}"
        );
        fight.rounds.truncate(1);
        let mut out = String::new();
        copies_note(&mut out, &fight);
        assert!(out.contains("raised a level: every traced round void"), "{out}");
    }

    /// A pair's pass row reads each variant beside the other, every frame and, as a diagnostic, its frames with
    /// no upload in flight (B9's owed figure, M6 Z1): the fixture's `on` arm has 6,100 of its 7,600 frames free
    /// of uploads, its `off` arm 400, under the tenth a reading needs. The frame's own row logs no such line.
    #[test]
    fn a_pair_reads_each_variant_beside_the_other() {
        let (text, _) = generate(false);
        let line = text.lines().find(|line| line.starts_with("| Desktop-Low | gpu main |")).expect(&text);
        assert_eq!(
            line,
            "| Desktop-Low | gpu main | 2.786 / 4.905 (r1); no upload (diagnostic) 2.600 / 4.500 (r1, 6,100 \
             frames) | every round void |"
        );
        assert!(text.contains("**void, the machine busy:** r1 at 9.5"), "a unit above the bound is void");
        // The same arm on a quiet machine.
        let off = std::fs::read_to_string(fixtures().join("lods.desktop-low.off.r1.log")).unwrap();
        assert_eq!(
            pair_cell(&rounds(&[&off]), "gpu main"),
            "3.100 / 5.200 (r1); no upload (diagnostic): under a tenth of its frames free of uploads"
        );
    }

    /// The no-upload figure is the valid round with the least no-upload p95, which need not be the round the
    /// every-frame figure reads; a void round's is left out, and a log from before the line prints none.
    #[test]
    fn a_pairs_no_upload_figure_reads_its_own_round() {
        let round = |every: [f64; 3], quiet: [f64; 2], lock: &str| {
            [
                overlapped_line("gpu main", every, Some(quiet), 4_900),
                format!(
                    "x INFO sapphire::sandbox: fight gpu reading phase=\"gpu\" backend=\"metal\" overlaps=true \
                     timed_frames=1000 no_upload_frames=600 in_flight_pct=40.0 taa_slow_in_flight_pct=0.0 \
                     taa_slow_no_upload_pct=0.0 post_slow_in_flight_pct=0.0 post_slow_no_upload_pct=0.0 \
                     slow_frames=90 lock={lock} lock_period_us=16667.0\n"
                ),
            ]
            .concat()
        };
        let pair = rounds(&[
            &round([4_000.0, 5_100.0, 6_000.0], [3_900.0, 4_950.0], "0.050"),
            &round([4_100.0, 5_300.0, 6_500.0], [3_800.0, 4_700.0], "0.050"),
            &round([3_000.0, 4_000.0, 5_000.0], [2_000.0, 3_000.0], "0.300"),
        ]);
        assert_eq!(
            pair_cell(&pair, "gpu main"),
            "4.000 / 5.100 (r1); no upload (diagnostic) 3.800 / 4.700 (r2, 600 frames)",
            "round 1 every frame, round 2 with no upload, the void round 3 in neither"
        );
        let before = fight_round(1_400.0, [3_000.0, 12_000.0, 13_000.0], Some(("0.050", 154)));
        assert_eq!(pair_cell(&rounds(&[&before]), "gpu frame"), "3.000 / 12.00 (r1)", "no line, no figure");
    }

    /// An unbudgeted CPU row's line, as the sandbox writes it.
    /// A pair's difference is read inside each round valid in both arms (M6 Z3): with `on` void in r1 and `off` in
    /// r2 its two cells come from two rounds, 0.5 ms apart by drift alone, and the table says no round has both.
    #[test]
    fn a_pairs_difference_is_read_inside_a_round() {
        let run = manifest().runs.iter().find(|run| run.variants.len() == 2).expect("a pair").clone();
        let pair = Run {
            variants: ["on", "off"]
                .map(|name| super::super::manifest::Variant {
                    name: name.into(),
                    args: Vec::new(),
                    content: None,
                })
                .into(),
            rows: vec!["gpu frame".into()],
            base: None,
            ..run
        };
        let tier = manifest().tiers[0].clone();
        let round = |gpu: f64, lock: &'static str| fight_round(2_000.0, [gpu, gpu, gpu], Some((lock, 100)));
        let table = |on: [(f64, &'static str); 3], off: [(f64, &'static str); 3]| {
            let arm = |read: [(f64, &'static str); 3]| {
                let logs = read.map(|(gpu, lock)| round(gpu, lock));
                rounds(&[&logs[0], &logs[1], &logs[2]])
            };
            let mut out = String::new();
            differences_table(&mut out, &pair, &tier, &[arm(on), arm(off)], None);
            out
        };
        let (valid, void) = ("0.04", "0.30");
        // `on` reads r2's 6.0 and `off` r1's 5.5 in their cells, and no round is valid in both.
        let apart = table(
            [(5_500.0, void), (6_000.0, valid), (6_000.0, void)],
            [(5_500.0, valid), (6_000.0, void), (6_000.0, void)],
        );
        assert!(
            apart.contains("| gpu frame | on − off | **none:** no round is valid in both arms"),
            "{apart}"
        );
        // +0.30, +0.32 and +0.10 ms round by round, though the rounds drift by 1 ms: a median of +0.30, inside
        // `off`'s own spread of 1 ms.
        let drifted = table(
            [(5_300.0, valid), (5_820.0, valid), (6_100.0, valid)],
            [(5_000.0, valid), (5_500.0, valid), (6_000.0, valid)],
        );
        assert!(
            drifted.contains("r1, r2, r3 | +0.300, within the spread (1.000), the differences within 0.220"),
            "{drifted}"
        );
        // The same cost over rounds that agree is beyond it.
        let steady = table(
            [(5_300.0, valid), (5_320.0, valid), (5_310.0, valid)],
            [(5_000.0, valid), (5_010.0, valid), (5_000.0, valid)],
        );
        assert!(
            steady.contains("+0.310, **beyond the spread** (0.010), the differences within 0.010"),
            "{steady}"
        );
    }

    /// A `seen` floor is the larger of the manifest's least and half the arm's own most (M6 Z3): the `ci` counts the
    /// least came from are sparser than the bench's, so a round that saw a fifth of what another saw fails.
    #[test]
    fn a_seen_floor_is_half_the_windows_most_where_that_is_more() {
        let batch = manifest();
        let mut run = batch.runs.iter().find(|run| run.variants.is_empty()).unwrap().clone();
        run.seen = vec![Seen {
            row: "lights".into(),
            arm: None,
            least: 100,
            tier_least: BTreeMap::new(),
            tiers: Vec::new(),
            at: SeenAt::P50,
            timing: None,
            counted: false,
        }];
        let tier = &batch.tiers[0];
        let round = |round, lights| Round {
            round,
            log: Log::parse(&count_line("drawn", "lights", [lights, lights, lights], None)),
            busy: None,
            end_load: None,
            trace: None,
        };
        let floors = |rounds: &Rounds| {
            let mut out = String::new();
            seen_floors_note(&mut out, &run, tier, &[("", rounds)], None);
            (not_seen(&run, tier, &[("", rounds)], None), out)
        };
        let (short, out) = floors(&Rounds { rounds: vec![round(1, 1_000), round(2, 200)] });
        assert!(short.len() == 1 && short[0].starts_with("r2 read 200 of `lights`"), "{short:?}");
        assert!(out.contains("`lights` at p50 ≥ 500 (half the arm's 1,000)"), "{out}");
        let (short, out) = floors(&Rounds { rounds: vec![round(1, 150), round(2, 120)] });
        assert!(short.is_empty(), "{short:?}");
        assert!(out.contains("`lights` at p50 ≥ 100 (the manifest's)"), "{out}");
    }

    /// The rows a unit must exercise fail where no verdict reads them (after M6 Z3's review): the trip stands in for
    /// a trip to another zone, and `judge` returns before its rows, so its own note fails them.
    #[test]
    fn a_stand_ins_unexercised_rows_fail_in_its_note() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let tier = &batch.tiers[0];
        let blank = Rounds { rounds: vec![counted_round(1, "nothing", 1)] };
        let trip = batch.run("trip").unwrap();
        assert!(trip.stands_in.is_some() && !trip.exercised.is_empty());
        assert!(!verdict::judges(trip, ""), "a stand-in is judged on nothing");
        let (mut out, mut failures) = (String::new(), Vec::new());
        exercised_note(&mut out, &mut failures, trip, tier, &blank, "");
        assert!(failures.len() == 1 && failures[0].starts_with("trip on desktop-high:"), "{failures:?}");
        // A run an exit test's verdict reads fails there, once, and not in its note.
        let fight = batch.run("district-fight").unwrap();
        assert!(verdict::judges(fight, "") && !fight.exercised.is_empty());
        let (mut out, mut failures) = (String::new(), Vec::new());
        exercised_note(&mut out, &mut failures, fight, tier, &blank, "");
        assert!(failures.is_empty() && out.contains("its subject didn't draw"), "{failures:?}");
    }

    /// The crowd's off arm is read against its on arm and judged on nothing by exit test 6 (after M6 Z3's review), so
    /// `crowd-hold`'s off arm, which serves nothing else, fails its unexercised rows in its own note; its on arm,
    /// and `crowd-tour`'s off arm (exit test 5 reads it), fail in their verdicts.
    #[test]
    fn the_crowds_off_arm_fails_its_unexercised_rows_in_its_note() {
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let tier = &batch.tiers[0];
        let blank = Rounds { rounds: vec![counted_round(1, "nothing", 1)] };
        let hold = batch.run("crowd-hold").unwrap();
        assert!(!verdict::judges(hold, "off") && verdict::judges(hold, "on"));
        assert!(verdict::judges(batch.run("crowd-tour").unwrap(), "off"));
        let (mut out, mut failures) = (String::new(), Vec::new());
        exercised_note(&mut out, &mut failures, hold, tier, &blank, "off");
        assert!(
            failures.len() == 1 && failures[0].starts_with("crowd-hold (off) on desktop-high:"),
            "{failures:?}"
        );
        let (mut out, mut failures) = (String::new(), Vec::new());
        exercised_note(&mut out, &mut failures, hold, tier, &blank, "on");
        assert!(failures.is_empty(), "{failures:?}");
    }

    /// One round of `row` counted `count` at every frame.
    fn counted_round(round: u32, row: &str, count: u64) -> Round {
        Round {
            round,
            log: Log::parse(&count_line("drawn", row, [count, count, count], None)),
            busy: None,
            end_load: None,
            trace: None,
        }
    }

    /// A `seen` with no arm judges each arm against its own floor, never the busiest arm's (after M6 Z3's review):
    /// `hold-under-menus` on Mobile-Low draws 8 and 7 interface draws under one menu and 20 and 19 under three, all
    /// above its least of 3, and half of 20 would fail the one-menu arms.
    #[test]
    fn a_seen_floor_is_each_arms_own_and_hold_under_menus_passes() {
        let batch = manifest();
        let mut run = batch.runs.iter().find(|run| run.variants.is_empty()).unwrap().clone();
        run.seen = vec![Seen {
            row: "ui draws".into(),
            arm: None,
            least: 3,
            tier_least: BTreeMap::new(),
            tiers: Vec::new(),
            at: SeenAt::P50,
            timing: None,
            counted: false,
        }];
        let tier = &batch.tiers[0];
        let arm = |count| Rounds {
            rounds: vec![counted_round(1, "ui draws", count), counted_round(2, "ui draws", count)],
        };
        let [one_on, one_off, three_on, three_off] = [arm(8), arm(7), arm(20), arm(19)];
        let arms =
            [("one-on", &one_on), ("one-off", &one_off), ("three-on", &three_on), ("three-off", &three_off)];
        assert!(not_seen(&run, tier, &arms, None).is_empty(), "{:?}", not_seen(&run, tier, &arms, None));
        let mut out = String::new();
        seen_floors_note(&mut out, &run, tier, &arms, None);
        assert!(
            out.contains(
                "one-on 4 (half the arm's 8), one-off 3 (the manifest's), three-on 10 (half the arm's 20)"
            ),
            "{out}"
        );
        // Within one arm the half-most still bites: a round of the three-menu arm that drew 4 fails, against 10.
        let short =
            Rounds { rounds: vec![counted_round(1, "ui draws", 20), counted_round(2, "ui draws", 4)] };
        let arms = [("one-on", &one_on), ("three-on", &short)];
        let missed = not_seen(&run, tier, &arms, None);
        assert!(missed.len() == 1 && missed[0].starts_with("three-on r2 read 4 of `ui draws`"), "{missed:?}");
    }

    /// Arms that differ by design pass at their own counts (after M6 Z3's review): a pair whose `off` arm draws a
    /// tenth of its `on` arm's lights, both well above the least, is seen in both.
    #[test]
    fn arms_that_differ_by_design_each_pass_their_own_floor() {
        let batch = manifest();
        let mut run = batch.runs.iter().find(|run| run.variants.is_empty()).unwrap().clone();
        run.seen = vec![Seen {
            row: "lights".into(),
            arm: None,
            least: 10,
            tier_least: BTreeMap::new(),
            tiers: Vec::new(),
            at: SeenAt::P50,
            timing: None,
            counted: false,
        }];
        let tier = &batch.tiers[0];
        let off = Rounds { rounds: vec![counted_round(1, "lights", 40), counted_round(2, "lights", 36)] };
        let on = Rounds { rounds: vec![counted_round(1, "lights", 400), counted_round(2, "lights", 390)] };
        let arms = [("off", &off), ("on", &on)];
        assert!(not_seen(&run, tier, &arms, None).is_empty(), "{:?}", not_seen(&run, tier, &arms, None));
    }

    /// A `seen` with `tiers` reads nothing on any other tier (M6 line 52): `field-crossfade` on Mobile-Low ends every
    /// fade the frame it starts, so `field chunks fading` reads 0 there, and the phones' rule is `field fades over the
    /// cap`'s.
    #[test]
    fn a_seen_with_tiers_ignores_other_tiers_readings() {
        let batch = manifest();
        let mut run = batch.runs.iter().find(|run| run.variants.is_empty()).unwrap().clone();
        let seen = |row: &str, tier: &str, at| Seen {
            row: row.into(),
            arm: None,
            least: 1,
            tier_least: BTreeMap::new(),
            tiers: vec![tier.into()],
            at,
            timing: None,
            counted: false,
        };
        run.seen = vec![
            seen("field chunks fading", "desktop-low", SeenAt::P95),
            seen("field fades over the cap", "mobile-low", SeenAt::Worst),
        ];
        let (desktop, phone) = (batch.tier("desktop-low").unwrap(), batch.tier("mobile-low").unwrap());
        let reads = |fading: u64, over: u64| {
            let lines = [
                count_line("drawn", "field chunks fading", [fading, fading, fading], None),
                count_line("drawn", "field fades over the cap", [0, 0, over], None),
            ];
            let round = |round| Round {
                round,
                log: Log::parse(&lines.join("\n")),
                busy: None,
                end_load: None,
                trace: None,
            };
            Rounds { rounds: vec![round(1), round(2)] }
        };
        let notes = |tier: &Tier, rounds: &Rounds| {
            let mut out = String::new();
            seen_floors_note(&mut out, &run, tier, &[("", rounds)], None);
            (not_seen(&run, tier, &[("", rounds)], None), out)
        };
        // The phone's walk fades nothing, and ends a fade on some frames: seen, by its own rule alone.
        let (short, out) = notes(phone, &reads(0, 3));
        assert!(short.is_empty(), "{short:?}");
        assert!(out.contains("seen floors: `field fades over the cap` at its most ≥ 1"), "{out}");
        assert!(!out.contains("field chunks fading"), "{out}");
        // The desktop fades and never meets the cap: seen, by its own rule alone.
        let (short, out) = notes(desktop, &reads(2, 0));
        assert!(short.is_empty(), "{short:?}");
        assert!(out.contains("`field chunks fading` at p95") && !out.contains("over the cap"), "{out}");
        // Each still fails on its own tier's rule.
        let (short, _) = notes(phone, &reads(2, 0));
        assert!(
            short.len() == 2 && short[0].contains("of `field fades over the cap` at its most"),
            "{short:?}"
        );
        let (short, _) = notes(desktop, &reads(0, 3));
        assert!(short.len() == 2 && short[0].contains("of `field chunks fading` at p95"), "{short:?}");
    }

    /// A probe whose subject isn't in its frames prints "not seen" where its times would be, and fails (M6 Z3): the
    /// lake's reflections walked the meadow, marched 14 pixels of 14,400, and would have read as free.
    #[test]
    fn a_probe_whose_subject_didnt_draw_prints_not_seen() {
        use super::super::manifest::{Frames, Share, Variant};
        let mut probes = manifest();
        probes.tiers.retain(|tier| tier.name == "desktop-low");
        let base = probes.runs.iter().find(|run| run.on("desktop-low") && run.variants.is_empty()).unwrap();
        let mut counting = base.clone();
        (counting.name, counting.timed, counting.phases) = ("counted-lake".into(), false, 1);
        counting.args = Vec::new();
        (counting.frames, counting.rounds) = (Frames::Count(700), Some(1));
        (counting.read, counting.exercised) = (vec![Read::Counts], Vec::new());
        (counting.serves, counting.beside, counting.lines) = (Vec::new(), None, Vec::new());
        let mut lake = Run { name: "lake".into(), timed: true, phases: 3, ..counting.clone() };
        let arm = |name: &str| Variant { name: name.into(), args: vec![name.into()], content: None };
        (lake.variants, lake.read) = (vec![arm("on"), arm("off")], vec![Read::Gpu]);
        lake.rows = vec!["gpu frame".into(), "water draws".into()];
        lake.seen = vec![Seen {
            row: "ssr marched".into(),
            arm: None,
            least: 720,
            tier_least: BTreeMap::new(),
            tiers: Vec::new(),
            at: SeenAt::P50,
            timing: None,
            counted: true,
        }];
        lake.counted_by = BTreeMap::from([("desktop-low".to_owned(), "counted-lake".to_owned())]);
        lake.share = Some(Share {
            of: "the trace's pixels on water".into(),
            row: 40.0,
            part: "ssr marched".into(),
            whole: Some("ssr pixels".into()),
            cap: BTreeMap::new(),
        });
        probes.runs = vec![lake, counting];
        let folder = std::env::temp_dir().join(format!("testkit_not_seen_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let written = |marched: Option<u64>| {
            for unit in probes.every_unit(None) {
                let log = if unit.run == 1 {
                    let Some(marched) = marched else { continue };
                    count_line("drawn", "ssr pixels", [14_400, 14_400, 9], None)
                        + "\n"
                        + &count_line("drawn", "ssr marched", [marched, marched, 9], None)
                } else {
                    let on = unit.variant == Some(0);
                    let gpu = if on { [5_100.0, 6_100.0, 7_000.0] } else { [5_000.0, 6_000.0, 7_000.0] };
                    fight_round(2_000.0, gpu, Some(("0.04", 100)))
                        + "\n"
                        + &count_line("cpu", "water draws", [3, 3, 9], None)
                };
                std::fs::write(folder.join(format!("{}.log", unit.name)), log).unwrap();
                let status = Status {
                    exit: Some(0),
                    timed_out: false,
                    seconds: 60.0,
                    load: None,
                    load_end: None,
                    opened: true,
                    command: String::new(),
                };
                status.write(&folder, &unit.name).unwrap();
            }
            report(&Inputs {
                manifest: &probes,
                logs: &folder,
                baseline: None,
                reference: None,
                commit: "",
                smoke: false,
            })
        };
        // Its counting run not run yet: nothing says its subject drew, so no time is printed either.
        let (unrun, failures) = written(None);
        assert!(unrun.contains("`counted-lake`, which counts its `ssr marched`, hasn't run"), "{unrun}");
        assert!(failures.iter().any(|failure| failure.contains("not seen")), "{failures:#?}");
        let (blind, failures) = written(Some(14));
        assert!(blind.contains("| Desktop-Low | gpu frame | **not seen** | **not seen** |"), "{blind}");
        assert!(blind.contains("| Desktop-Low | water draws | 3 / 9 | 3 / 9 |"), "its count stays: {blind}");
        let why = "counted-lake r1 read 14 of `ssr marched` at p50, and 720 say its subject drew";
        assert!(blind.contains(why), "{blind}");
        assert!(!blind.contains("round by round:"), "{blind}");
        assert!(failures.iter().any(|failure| failure.contains("not seen")), "{failures:#?}");
        // Seen, its difference is printed raw and scaled by the counted share, 40% over 10%.
        let (seen, failures) = written(Some(1_440));
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(failures.len(), 1, "{failures:#?}");
        assert!(failures[0].contains("historical logs"));
        assert!(seen.contains("The trace's pixels on water: 10.0% at the median, by count"), "{seen}");
        assert!(seen.contains("`ssr marched` 1,440 of `ssr pixels` 14,400, `counted-lake`"), "{seen}");
        assert!(seen.contains("| gpu frame | on − off | r1 | +0.100,"), "{seen}");
        assert!(seen.contains("| +0.400 / +0.400 |"), "{seen}");
    }

    /// A plain bench's GPU figures take the display lock's rule as a fight's do (M6 Z3): its void round is left out,
    /// and with none valid no figure is printed.
    #[test]
    fn a_plain_bench_beside_a_locked_display_is_void() {
        let round = |gpu: f64, lock: &str| {
            format!(
                "x INFO sapphire::sandbox: bench frames=480 cpu_us_p50=900.0 cpu_us_p99=1200.0\n\
                 x INFO sapphire::sandbox: bench gpu frames=480 gpu_frame_us={gpu}\n\
                 x INFO sapphire::sandbox: bench gpu reading phase=\"gpu\" backend=\"metal\" overlaps=true \
                 timed_frames=480 slow_frames=48 lock={lock} lock_period_us=16666.667\n"
            )
        };
        let one = rounds(&[&round(4_000.0, "0.312"), &round(4_100.0, "0.051")]);
        assert_eq!(one.field("gpu_frame_us"), Some(Ok(4_100.0)), "round 1 read less, void");
        assert_eq!(pair_cell(&one, "gpu_frame_us"), "4.100");
        assert_eq!(one.field("cpu_us_p50"), Some(Ok(900.0)), "the lock voids the GPU's rows alone");
        let none = rounds(&[&round(4_000.0, "0.312")]);
        assert_eq!(pair_cell(&none, "gpu_frame_us"), "every round void");
        assert_eq!(pair_cell(&none, "cpu_us_p50"), "0.900");
    }

    /// A machine that got busy as a round ran voids it, its CPU rows too (M6 Z3), once the window is calibrated
    /// (`load-limits.ron` in the batch's folder): an end over its kind's limit voids its round, and so does the
    /// start of a unit after its sitting's first, held to that limit and not to 8, since it starts as the one before
    /// ended (after M6 Z3's review). With no file an end over 8 is only said, and every start is held to 8.
    #[test]
    fn a_round_a_busy_machine_ended_is_void() {
        let folder = std::env::temp_dir().join(format!("testkit_busy_round_{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut batch = manifest();
        batch.runs.retain(|run| run.timed && run.variants.is_empty() && run.devices.is_empty());
        batch.runs.truncate(1);
        batch.tiers.retain(|tier| batch.runs[0].on(&tier.name));
        batch.tiers.truncate(1);
        let units = batch.units(None);
        assert_eq!(units.len(), 2, "two rounds, one sitting");
        // r1 opened the sitting, quiet, and ended at 13; r2 started after it, at `start`.
        let write = |start: f64, end: f64| {
            for (unit, (cpu, load, load_end, opened)) in
                units.iter().zip([(2_000.0, 2.0, end, true), (3_000.0, start, 2.0, false)])
            {
                let log = fight_round(cpu, [5_000.0, 6_000.0, 7_000.0], Some(("0.04", 100)));
                std::fs::write(folder.join(format!("{}.log", unit.name)), log).unwrap();
                let status = Status {
                    exit: Some(0),
                    timed_out: false,
                    seconds: 60.0,
                    load: Some(load),
                    load_end: Some(load_end),
                    opened,
                    command: String::new(),
                };
                status.write(&folder, &unit.name).unwrap();
            }
            let statuses: BTreeMap<&str, Option<Status>> =
                units.iter().map(|unit| (unit.name.as_str(), Status::read(&folder, &unit.name))).collect();
            let inputs = Inputs {
                manifest: &batch,
                logs: &folder,
                baseline: None,
                reference: None,
                commit: "",
                smoke: false,
            };
            gather(&inputs, &units, &statuses, 0, 0, None)
        };
        let voids = |rounds: &Rounds| rounds.rounds.iter().map(Round::void).collect::<Vec<_>>();

        // No file: ends only warn; r2's start of 7 is under 8.
        let unbound = write(7.0, 13.0);
        assert_eq!(voids(&unbound), [false, false], "no limit voids no end");
        let mut said = String::new();
        load_note(&mut said, &batch, &unbound, "");
        assert!(
            said.contains("ended over the start's load of 8: r1 at 13.0") && said.contains("calibrate"),
            "{said}"
        );
        // No file, and a later unit starts over 8: held to 8 as before.
        assert_eq!(voids(&write(11.0, 6.0)), [false, true]);

        // Calibrated at 13 for the run's kind on its tier.
        let limits = LoadLimits {
            limits: vec![limits::Limit {
                tier: batch.tiers[0].name.clone(),
                kind: batch.runs[0].kind(),
                highest: 11.0,
                limit: 13.0,
                sitting: 1,
                with: Vec::new(),
            }],
        };
        std::fs::write(folder.join(limits::FILE), sapphire_serialize::to_ron(&limits).unwrap()).unwrap();
        let rounds = write(11.0, 13.0);
        assert_eq!(voids(&rounds), [false, false], "a unit 2 starting at 11 under a limit of 13 is valid");
        assert_eq!(voids(&write(14.0, 13.0)), [false, true], "and at 14 void");
        let rounds = write(11.0, 13.5);
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(voids(&rounds), [true, false], "an end over its kind's limit voids its round");
        for (phase, row, p95) in [("cpu", "cpu frame", 3_000.0), ("gpu", "gpu frame", 6_000.0)] {
            let TimedCell::Round(round, timed) = rounds.judged(phase, row) else { panic!("{row} unread") };
            assert_eq!((round, timed.p95), (2, p95), "{row}");
        }
        let mut note = String::new();
        load_note(&mut note, &batch, &rounds, "");
        assert!(note.contains("**void, the machine busy:** r1 at 13.5"), "{note}");
    }

    /// A suspect limit fails the report, which prints each limit with its highest end and sitting (after M6 Z3's
    /// review); a unit voided twice by its end alone, its start within bound, is named with how to calibrate with it
    /// rather than running it again (both after that review).
    #[test]
    fn a_suspect_limit_and_a_unit_voided_twice_by_its_end_fail_the_report() {
        let folder = std::env::temp_dir().join(format!("testkit_suspect_limit_{}", std::process::id()));
        std::fs::create_dir_all(folder.join("void")).unwrap();
        let mut batch = manifest();
        batch.runs.retain(|run| run.timed && run.variants.is_empty() && run.devices.is_empty());
        batch.runs.truncate(1);
        batch.tiers.retain(|tier| batch.runs[0].on(&tier.name));
        batch.tiers.truncate(1);
        let (tier, kind) = (batch.tiers[0].name.clone(), batch.runs[0].kind());
        let limit = |highest: f32| limits::Limit {
            tier: tier.clone(),
            kind,
            highest,
            limit: highest + 2.0,
            sitting: 1,
            with: Vec::new(),
        };
        let write = |limits: &LoadLimits| {
            std::fs::write(folder.join(limits::FILE), sapphire_serialize::to_ron(limits).unwrap()).unwrap();
        };
        let run = |batch: &ScaleBench| {
            report(&Inputs {
                manifest: batch,
                logs: &folder,
                baseline: None,
                reference: None,
                commit: "",
                smoke: false,
            })
        };
        write(&LoadLimits { limits: vec![limit(20.0)] });
        let (text, failures) = run(&batch);
        assert!(text.contains("22.0 (highest end 20.0, sitting 1)"), "{text}");
        assert!(
            failures.iter().any(|why| why.contains("is suspect") && why.contains("move sitting 1 to void/")),
            "{failures:?}"
        );

        // A quiet limit: no suspect, and r2, which started after r1 within the limit and ended over it, twice.
        write(&LoadLimits { limits: vec![limit(9.0)] });
        let (_, failures) = run(&batch);
        assert!(!failures.iter().any(|why| why.contains("suspect")), "{failures:?}");
        let unit = batch.units(None).remove(1);
        let status = |load_end| Status {
            exit: Some(0),
            timed_out: false,
            seconds: 60.0,
            load: Some(9.0),
            load_end: Some(load_end),
            opened: false,
            command: String::new(),
        };
        let log = fight_round(2_000.0, [5_000.0, 6_000.0, 7_000.0], Some(("0.04", 100)));
        std::fs::write(folder.join(format!("{}.log", unit.name)), &log).unwrap();
        status(12.0).write(&folder, &unit.name).unwrap();
        status(11.5).write(&folder.join("void"), &unit.name).unwrap();
        let (text, failures) = run(&batch);
        let twice = format!(
            "{} was voided twice by its end alone (11.5, then 12.0, over its kind's limit of 11.0",
            unit.name
        );
        assert!(
            text.contains(&twice) && failures.iter().any(|why| why.contains("calibrate --with")),
            "{failures:?}"
        );
        // Once alone is a busy round, run again as any other.
        std::fs::remove_file(folder.join("void").join(format!("{}.status", unit.name))).unwrap();
        let (_, failures) = run(&batch);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(!failures.iter().any(|why| why.contains("voided twice")), "{failures:?}");
    }

    fn cpu_line(row: &str, [p50, p95, worst]: [f64; 3]) -> String {
        format!(
            "x INFO sapphire::sandbox: fight row phase=\"cpu\" row=\"{row}\" samples=100 p50_us={p50:.1} \
             p95_us={p95:.1} p99_us={worst:.1} worst_us={worst:.1} worst_tick=1 budget_us=None proposed_us=None \
             over_p50=false over_worst=false\n"
        )
    }

    /// A pair's frames over 4 ms read round by round, the efficiency cores' part beside each (M6 J3's kill line),
    /// from the cpu phase alone; a log from before J3 counts none.
    #[test]
    fn a_pairs_tail_frames_read_by_round_and_core() {
        let by_core = |phase: &str, core: &str, tails: u32| {
            format!(
                "x INFO sapphire::sandbox: frames by core phase=\"{phase}\" core=\"{core}\" samples=800 share=0.500 \
                 cpu_over_4ms={tails} cpu_us_p50=\"990.0\" cpu_us_p95=\"1400.0\" cpu_us_worst=\"9000.0\"\n"
            )
        };
        let round = |performance: u32, efficiency: u32| {
            [by_core("first", "efficiency", 99), by_core("cpu", "performance", performance)]
                .into_iter()
                .chain([by_core("cpu", "efficiency", efficiency)])
                .collect::<String>()
        };
        let classed = rounds(&[&round(5, 21), &round(1_200, 3)]);
        assert_eq!(tails_cell(&classed).as_deref(), Some("26 (21 E) r1, 1,203 (3 E) r2"));
        let before = "x INFO sapphire::sandbox: frames by core phase=\"cpu\" core=\"performance\" samples=980 \
                      share=0.980 cpu_us_p50=\"990.0\" cpu_us_p95=\"1400.0\" cpu_us_worst=\"9000.0\"\n";
        assert_eq!(tails_cell(&rounds(&[before])), None);
        assert_eq!(tails_cell(&rounds(&[""])), None);
    }

    /// Each span's wall time stands beside the thread's CPU time over it, both from the round the wall row is
    /// judged on, and that round's frames by core with theirs (M6 B3); the spans' own rows leave the CPU table.
    #[test]
    fn a_spans_wall_time_reads_beside_its_time_on_a_core() {
        let round = |cpu_p95: f64, on_core_p50: f64| {
            [
                cpu_line("cpu frame", [1_000.0, cpu_p95, 9_000.0]),
                cpu_line("gpu wait", [3_000.0, 4_000.0, 6_000.0]),
                cpu_line("cpu frame on core", [on_core_p50, 1_000.0, 2_000.0]),
                cpu_line("record", [400.0, 600.0, 6_660.0]),
                cpu_line("record on core", [350.0, 500.0, 900.0]),
                cpu_line("gpu wait on core", [20.0, 40.0, 80.0]),
                "x INFO sapphire::sandbox: frames by core phase=\"cpu\" core=\"performance\" samples=980 share=0.980 \
                 cpu_over_4ms=12 cpu_us_p50=\"990.0\" cpu_us_p95=\"1400.0\" cpu_us_worst=\"9000.0\" \
                 on_core_us_p50=\"900.0\" on_core_us_p95=\"1000.0\"\n"
                    .to_owned(),
            ]
            .concat()
        };
        let fight = rounds(&[&round(1_500.0, 700.0), &round(1_400.0, 800.0)]);
        let mut out = String::new();
        spans_table(&mut out, &fight);
        let line =
            |span: &str| out.lines().find(|line| line.starts_with(&format!("| {span} |"))).expect(&out);
        // Round 2 has the lesser p95, so both figures are its own.
        assert_eq!(
            line("Cpu frame"),
            "| Cpu frame | 1.000 / 1.400 / 9.000 (r2) | 0.800 / 1.000 / 2.000 | 0.200 |"
        );
        assert_eq!(line("Record"), "| Record | 0.400 / 0.600 / 6.660 (r1) | 0.350 / 0.500 / 0.900 | 0.050 |");
        assert_eq!(
            line("Gpu wait"),
            "| Gpu wait | 3.000 / 4.000 / 6.000 (r1) | 0.020 / 0.040 / 0.080 | 2.980 |"
        );
        assert!(
            out.contains("| Performance (level 0) | 980 | 98.0% | 0.990 / 1.400 | 0.900 / 1.000 | 12 |"),
            "{out}"
        );
        assert!(
            out.contains("| Span | Wall | On core | Wall p50 less on-core p50 |")
                && out.contains("difference of medians"),
            "the last column says what it is (B3's review): {out}"
        );
        assert!(out.contains("CPU frames by the kind of core they ended on (r2)"), "{out}");
        let mut table = String::new();
        timed_table(&mut table, &fight, None, "baseline", "cpu", |row| {
            !row.starts_with("gpu ") && !row.ends_with(" on core") && row != "record"
        });
        assert!(
            table.contains("| Cpu frame |") && !table.contains("On core") && !table.contains("| Record |")
        );
        // A log from before the thread's CPU time was read prints no such table.
        let mut none = String::new();
        spans_table(&mut none, &rounds(&[&fight_round(1_400.0, [3_000.0, 12_000.0, 13_000.0], None)]));
        assert!(none.is_empty(), "{none}");
    }

    /// The frames a phase left out are rows of their own, every round's, by reason (M6 B3): the restart with its
    /// own time, a reason with no frames said as none, and nothing at all from a log from before them.
    #[test]
    fn the_frames_left_out_are_rows_of_their_own() {
        let log = "x INFO sapphire::sandbox: fight excluded phase=\"cpu\" reason=\"restart\" frames=2 \
                   cpu_us_p50=\"8100.0\" cpu_us_worst=\"9200.0\" worst_tick=1 on_core_us_worst=\"8900.0\" \
                   restart_us_p50=\"7850.0\" restart_us_worst=\"7880.0\" allocations=22200 allocations_worst=11100 \
                   bytes=900000 step_allocations=0\n\
                   x INFO sapphire::sandbox: fight excluded phase=\"gpu\" reason=\"untimed\" frames=0\n\
                   x INFO sapphire::sandbox: fight excluded phase=\"gpu\" reason=\"incomplete\" frames=1 \
                   cpu_us_p50=\"2100.0\" cpu_us_worst=\"2100.0\" worst_tick=480 on_core_us_worst=\"1900.0\" \
                   restart_us_p50=\"0.0\" restart_us_worst=\"0.0\" allocations=40 allocations_worst=40\n\
                   x INFO sapphire::sandbox: fight excluded phase=\"gpu\" reason=\"restart\" frames=3 \
                   cpu_us_p50=\"1500.0\" cpu_us_worst=\"2500.0\" worst_tick=1 restart_us_p50=\"4.6\" \
                   restart_us_worst=\"21.0\" restart_allocations_worst=4 allocations=19692 allocations_worst=8754\n\
                   x INFO sapphire::sandbox: bench excluded phase=\"cpu\" reason=\"warm-up\" frames=60 \
                   cpu_us_p50=\"1200.0\" cpu_us_worst=\"45000.0\" worst_frame=0 allocations=6000 \
                   allocations_worst=5000\n";
        let mut out = String::new();
        excluded_table(&mut out, &rounds(&[log]));
        assert!(
            out.contains(
                "| r1 | cpu | restart | 2 | 8.100 / 9.200 @ tick 1 | 8.900 | 7.850 / 7.880 | 22,200 / 11,100 |"
            ),
            "{out}"
        );
        assert!(out.contains("| r1 | gpu | untimed | none |"), "{out}");
        assert!(
            out.contains("| r1 | gpu | incomplete | 1 | 2.100 / 2.100 @ tick 480 | 1.900 |  | 40 / 40 |"),
            "a frame with a pair dropped (B3's review): {out}"
        );
        assert!(
            out.contains(
                "| r1 | gpu | restart | 3 | 1.500 / 2.500 @ tick 1 | not read | 0.005 / 0.021, 4 allocated on its \
                 thread | 19,692 / 8,754 |"
            ),
            "a restart spread over frames (M6 J2), with its share's allocations on the frame's thread: {out}"
        );
        assert!(
            out.contains("| r1 | cpu | warm-up | 60 | 1.200 / 45.00 | not read |  | 6,000 / 5,000 |"),
            "a plain bench's warm-up, which has no tick: {out}"
        );
        let mut none = String::new();
        excluded_table(&mut none, &rounds(&[&fight_round(1_400.0, [3_000.0, 12_000.0, 13_000.0], None)]));
        assert!(none.is_empty(), "{none}");
    }

    /// A run that reads the GPU rows alone (a `[Gpu]` or `[Gpu, Cast]` unit or probe) prints its frames left out,
    /// as a run reading the CPU rows does, and a run reading both prints them once (the backfill fix's review).
    #[test]
    fn a_gpu_runs_left_out_frames_print_too() {
        let log = "x INFO sapphire::sandbox: fight excluded phase=\"gpu\" reason=\"incomplete\" frames=2 \
                   cpu_us_p50=\"2100.0\" cpu_us_worst=\"2300.0\" worst_tick=480 on_core_us_worst=\"1900.0\" \
                   restart_us_p50=\"0.0\" restart_us_worst=\"0.0\" allocations=40 allocations_worst=40\n";
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let tier = manifest.tier("desktop-low").expect("a tier").clone();
        let left_out = |name: &str| {
            let run = manifest.run(name).expect("the run");
            let mut out = String::new();
            section(&mut out, &mut Vec::new(), &manifest, run, &tier, &rounds(&[log]), None);
            (run.read.clone(), out.matches("Frames left out of the rows").count(), out)
        };
        let (read, tables, out) = left_out("character-lods");
        assert!(!read.contains(&Read::Cpu) && read.contains(&Read::Gpu), "{read:?}");
        assert_eq!(tables, 1, "{out}");
        assert!(out.contains("| r1 | gpu | incomplete | 2 | 2.100 / 2.300 @ tick 480 | 1.900 |"), "{out}");
        let (read, tables, out) = left_out("district-fight");
        assert!(read.contains(&Read::Cpu) && read.contains(&Read::Gpu), "{read:?}");
        assert_eq!(tables, 1, "once, under the CPU rows: {out}");
    }

    /// An overlapped phase's verdict and queue print under the run (M6 B7), and nothing where no round overlapped.
    #[test]
    fn an_overlapped_phase_prints_its_verdict() {
        let log = "x INFO sapphire::sandbox: bench overlap phase=\"gpu\" tier=\"Mobile-Low\" frames=659 \
                   phase_frames=700 timed=690 limited=\"cpu\" waited_pct=45.1 lined_up_by=\"waits\" lined_up=315 \
                   behind_us_p50=\"2056.9\" behind_us_p95=\"3685.3\" queue_age_us_p50=\"4678.6\" \
                   queue_age_us_p95=\"6532.1\" queue_age_us_worst=\"7808.0\"\n";
        let mut out = String::new();
        overlap_table(&mut out, &rounds(&[log]));
        assert!(
            out.contains("| r1 | gpu | cpu | 45.1% | waits | 2.057 / 3.685 | 4.679 / 6.532 / 7.808 | 659 (690 timed of 700) |"),
            "{out}"
        );
        let mut none = String::new();
        overlap_table(&mut none, &rounds(&[&fight_round(1_400.0, [3_000.0, 12_000.0, 13_000.0], None)]));
        assert!(none.is_empty(), "{none}");
    }

    #[test]
    fn the_coast_dive_and_the_desktop_caustics_pass_must_run() {
        let coast = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let probes = ScaleBench::parse(include_str!("../../../../bench/probes.ron")).unwrap();
        let dive = coast.run("nature-coast").unwrap();
        let sun = probes.run("water-caustics").unwrap();
        let wet = count_line("cpu", "water frames under water", [0, 1, 1], None);
        let pass = count_line("cpu", "water dive passes", [0, 1, 1], None);
        let untimed = format!("{wet}\n{pass}");
        let full = format!(
            "{untimed}\nx INFO sapphire::sandbox: fight row phase=\"gpu\" row=\"gpu main under water\" samples=10 p50_us=1 p95_us=2 p99_us=3 worst_us=3 worst_tick=1"
        );
        for tier in &coast.tiers {
            assert_eq!(
                not_seen(dive, tier, &[("walk", &rounds(&[""])), ("dive", &rounds(&[&wet, ""]))], None).len(),
                1
            );
            assert!(
                not_seen(sun, tier, &[("off", &rounds(&[&wet])), ("on", &rounds(&[&full]))], None).is_empty()
            );
            if tier.name.starts_with("desktop") {
                for bad in
                    [full.replace("phase=\"gpu\"", "phase=\"cpu\""), full.replace("samples=10", "samples=0")]
                {
                    assert_eq!(not_seen(sun, tier, &[("on", &rounds(&[&bad]))], None).len(), 1);
                }
            }
            assert_eq!(
                not_seen(sun, tier, &[("on", &rounds(&[&wet, &untimed]))], None).len(),
                if tier.name.starts_with("desktop") { 3 } else { 0 }
            );
        }
    }

    #[test]
    fn exit_seven_needs_both_rounds_of_all_eight_counted_arms_per_tier() {
        use std::fs;
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let folder = std::env::temp_dir().join(format!("testkit_exit_seven_{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let missing = || {
            let (_, failures) = report(&Inputs {
                manifest: &batch,
                logs: &folder,
                baseline: None,
                reference: None,
                commit: "coverage",
                smoke: false,
            });
            failures
                .into_iter()
                .filter(|f| f.contains("missing exit test 7 counting unit"))
                .collect::<Vec<_>>()
        };
        let record = |unit: &Unit| {
            let phase = pipeline_phases(&batch.runs[unit.run])[0];
            let event = if phase == "drawn" { "zone walk" } else { "fight pipelines phase=first" };
            let log = format!("x INFO sandbox: {event} first_use=0 frame_thread=0 frame_waits=0 rebuilt=0");
            fs::write(folder.join(format!("{}.log", unit.name)), log).unwrap();
            Status {
                exit: Some(0),
                timed_out: false,
                seconds: 10.0,
                load: None,
                load_end: None,
                opened: true,
                command: String::new(),
            }
            .write_result(&folder, &unit.name)
            .unwrap();
        };
        assert_eq!(missing().len(), 64);
        for unit in batch.counting(None) {
            record(&unit);
        }
        let left = missing();
        assert_eq!(left.len(), 8);
        assert!(left.iter().all(|why| why.starts_with("counted-streaming.")));
        for unit in batch.units(None).iter().filter(|unit| unit.name.starts_with("counted-streaming.")) {
            record(unit);
        }
        assert!(missing().is_empty());
        fs::remove_file(folder.join("counted-streaming.mobile-low.r2.log")).unwrap();
        assert_eq!(missing(), ["counted-streaming.mobile-low.r2: missing exit test 7 counting unit"]);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn exit_seven_and_the_detail_table_count_one_failure_together() {
        let mut batch = manifest();
        batch.runs.retain(|run| run.name == "counted");
        batch.runs[0].serves = vec![7];
        batch.rounds = 1;
        let unit = "counted.desktop-low.r1";
        let dir = std::env::temp_dir().join(format!("sapphire_scale_once_{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::copy(fixtures().join("counted.desktop-low.r2.status"), dir.join(format!("{unit}.status")))
            .unwrap();
        std::fs::write(
            dir.join(format!("{unit}.log")),
            "x INFO sapphire::sandbox: zone walk first_use=1 frame_thread=0 frame_waits=0 rebuilt=0",
        )
        .unwrap();
        let inputs = Inputs {
            manifest: &batch,
            logs: &dir,
            baseline: None,
            reference: None,
            commit: "test",
            smoke: false,
        };
        let (text, failures) = report(&inputs);
        assert_eq!(failures.iter().filter(|why| why.contains("first use 1")).count(), 1, "{failures:?}");
        assert!(text.matches("first use 1").count() >= 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pipeline_tables_hold_each_phase_and_counter_in_each_round() {
        let mut batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        // This table runs alone, without the exit test that otherwise reports its failures.
        batch.runs.iter_mut().for_each(|run| run.serves.clear());
        for name in ["counted-day", "counted-ships", "counted-nature", "district-fight"] {
            let run = batch.run(name).unwrap();
            let phases = match name {
                "counted-ships" => vec!["first"],
                "district-fight" => vec!["first", "cpu", "gpu"],
                _ => vec!["drawn"],
            };
            let rows = phases.iter().map(|&phase| {
                let message = if phase == "drawn" { "zone walk".into() } else { format!("fight pipelines phase={phase}") };
                format!("x INFO sapphire::sandbox: {message} first_use=0 frame_thread=0 frame_waits=0 rebuilt=0\n")
            }).collect::<Vec<_>>();
            let good = rows.concat();
            let read = |second: &str| {
                let mut failures = Vec::new();
                let mut out = String::new();
                pipelines(&mut out, &mut failures, run, &batch.tiers[0], &rounds(&[&good, second]), "");
                assert!(out.contains("rebuilt 0"));
                for failure in &failures {
                    assert!(failure.contains(name) && failure.contains("r2"), "{failure}");
                }
                failures
            };
            assert!(read(&good).is_empty());
            for row in &rows {
                assert!(!read(&good.replace(row, "")).is_empty());
            }
            for field in ["first_use", "frame_thread", "frame_waits", "rebuilt"] {
                let bad = good.replace(&format!("{field}=0"), &format!("{field}=1"));
                assert_eq!(read(&bad).len(), phases.len());
            }
        }
    }
}
