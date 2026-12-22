//! Whether a worst frame over its line recurs (M6 B10d): a fight replays the same scenario in each of its phases
//! (cold, CPU, GPU), each fight of a phase and each round, so a tick is much the same work wherever it's read, and
//! a frame that only one reading of its tick makes slow was the machine's, not the engine's. Desktop-Low's
//! `district-fight` read 1.329 ms of secondary motion at tick 321 of one round's CPU phase at 3731a8f1a, where the
//! same tick read 0.18 to 0.28 everywhere else and every main-thread phase of that frame ran about twice as slow.
//!
//! - **A reading recurs** where another playthrough (the unit's other fights, phases and counted rounds, those its
//!   worst frame is read on) reads at least [`RECURS`] of it within [`NEAR`] frames' ticks of its tick: work that
//!   isn't locked to the tick, a texture's upload landing when its read completes, can fall a tick or two apart. A
//!   worst frame over its line that doesn't recur is a one-off, and the report gives beside it the worst frame of
//!   the judged phase that does.
//! - **The CPU and GPU phases and the other rounds replay the same work tick by tick; the cold phase (`first`) may
//!   not,** since it warms up and streams in as it goes. It can show that a tick recurs, never that it doesn't,
//!   and the disturbance's medians leave it out.
//! - **Read from the trace** (`--bench-trace`): each frame's row, its fight and tick, the restart frames the rows
//!   leave out, and the main thread's phases, which show the disturbance: at the tick, each against the same
//!   tick's median elsewhere, and the window of frames around it in its fight whose CPU frame reads [`SLOWER`]
//!   times its tick's or more.
//! - **No verdict reads it.** The row keeps its over; the label is for the reader, and the exit test's judgement is
//!   the orchestrator's. A unit with no trace, a row the trace has no column for, a trace whose frame at the worst
//!   tick isn't the row's worst, or a tick no other playthrough holds is labelled nothing.

use std::collections::BTreeMap;

use super::{Round, Rounds, median, ms};
use crate::scale::log::Entry;

/// The trace's columns a row is read from, summed: `texture streaming` is the streamer's time and the coverage
/// estimate's (`fight_bench::counts`' `texture_streaming`), each written in whole µs.
const COLUMNS: [(&str, &[&str]); 3] = [
    ("cpu frame", &["cpu"]),
    ("secondary motion", &["springs"]),
    ("texture streaming", &["streaming_us", "coverage_us"]),
];

/// The main thread's phases as the trace names them, which a slower core or a descheduled thread slows together.
const MAIN_THREAD: [&str; 6] = ["scene_step", "simulation", "packet", "camera", "prepare", "record"];

/// The share of a reading another reading of its tick must reach for it to recur: a frame more than 1.5 times every
/// other reading of its tick is a one-off (survey F's E4).
const RECURS: f64 = 2.0 / 3.0;

/// A frame of the window is slower where its CPU frame reads this many times the same tick's median elsewhere.
const SLOWER: f64 = 1.2;

/// The frames under [`SLOWER`] a window spans between two slower ones.
const GAP: usize = 3;

/// How many frames' ticks apart two readings still count as one tick's: a tick's steps a frame (one on the
/// desktops, two on Mobile-Low) times this.
const NEAR: u64 = 2;

/// The cold phase, which may not replay the others' work tick by tick.
const COLD: &str = "first";

/// The trace writes a row to 0.1 µs, or in whole µs; a frame over the round's logged worst by more is one its row
/// left out (a tick outside `--bench-ticks`).
const ROUNDING_US: f64 = 1.0;

/// A worst frame over its line that no other reading of its tick repeats.
#[derive(Debug, PartialEq)]
pub(super) struct OneOff {
    pub tick: u64,
    pub round: u32,
    pub phase: String,
    /// The frame's reading of the row, in µs.
    pub value: f64,
    /// The ticks read as its own (its tick, give or take [`NEAR`] frames' steps).
    pub near: u64,
    /// The tick elsewhere, the most of each other playthrough: (round, phase, fight, µs); the fight is shown
    /// where a phase plays more than one.
    pub elsewhere: Vec<(u32, String, u64, f64)>,
    /// Whether a phase plays more than one fight.
    pub fights: bool,
    /// What the frame's main thread read against the same tick elsewhere, where the trace has its phases.
    pub disturbance: Option<Disturbance>,
    /// The worst frame of the judged phase that does recur; `None` where none does.
    pub recurring: Option<Recurring>,
}

/// The main thread over the one-off frame and around it.
#[derive(Debug, PartialEq)]
pub(super) struct Disturbance {
    /// The frame's CPU frame and the same tick's median in its phase's other fights and rounds (or, with none, the
    /// other phases but the cold one), in µs.
    pub cpu: (f64, f64),
    /// The least and most of the main thread's phases over the same tick's median elsewhere.
    pub phases: (f64, f64),
    /// The thread's time on a core over the same tick's median elsewhere, where the OS says.
    pub on_core: Option<f64>,
    /// The frames around it in its fight whose CPU frame reads [`SLOWER`] times their tick's or more.
    pub window: Window,
    /// Whether the medians are the phase's own other fights and rounds; else, with none, the other warm phases.
    pub same_phase: bool,
}

#[derive(Debug, PartialEq)]
pub(super) struct Window {
    pub first_tick: u64,
    pub last_tick: u64,
    pub frames: usize,
    pub slower: usize,
    /// Its frames whose main thread ended on a core of level 1 or more (the trace's `core`).
    pub level_one: usize,
}

/// The worst frame of the judged phase that recurs, and the readings elsewhere that make it recur, least and most,
/// in µs.
#[derive(Debug, PartialEq)]
pub(super) struct Recurring {
    pub tick: u64,
    pub round: u32,
    pub value: f64,
    pub elsewhere: (f64, f64),
}

impl OneOff {
    /// The verdict cell's label: "one-off at tick 321 (r1); the worst that recurs 0.424 at tick 1002 (r1), under
    /// its line".
    pub fn label(&self, translated: Option<f64>) -> String {
        let recurring = match &self.recurring {
            // A disturbed reading of a tail that recurs: the tick's own reading elsewhere in the phase.
            Some(recurring) if recurring.tick == self.tick => format!(
                "the tick's recurring reading {} (r{}), {}",
                ms(recurring.value),
                recurring.round,
                against(recurring.value, translated)
            ),
            Some(recurring) => format!(
                "the worst that recurs {} at tick {} (r{}), {}",
                ms(recurring.value),
                recurring.tick,
                recurring.round,
                against(recurring.value, translated)
            ),
            None => "no frame of it recurs".to_owned(),
        };
        format!("one-off at tick {} (r{}); {recurring}", self.tick, self.round)
    }

    /// The note under the table: the tick's other readings, the disturbance and the frame that recurs.
    pub fn detail(&self, translated: Option<f64>) -> String {
        let elsewhere: Vec<String> = self
            .elsewhere
            .iter()
            .map(|(round, phase, fight, value)| {
                let fight = if self.fights { format!(" fight {fight}") } else { String::new() };
                format!("{} (r{round} `{phase}`{fight})", ms(*value))
            })
            .collect();
        let mut text = format!(
            "r{}'s `{}` phase read {} ms at tick {}; its other fights, phases and rounds read at most {} \
             within {} ticks of it, none two-thirds of it (the cold `{COLD}` phase may not replay the same work \
             tick by tick).",
            self.round,
            self.phase,
            ms(self.value),
            self.tick,
            elsewhere.join(", "),
            self.near
        );
        if let Some(disturbance) = &self.disturbance {
            let (frame, usual) = disturbance.cpu;
            let (least, most) = disturbance.phases;
            let on_core = disturbance
                .on_core
                .map_or_else(String::new, |ratio| format!(", its time on a core {ratio:.2}×"));
            let window = &disturbance.window;
            let baseline = if disturbance.same_phase {
                "the phase's other fights and rounds"
            } else {
                "its other warm phases (the phase plays the tick once)"
            };
            text.push_str(&format!(
                " Its main thread: CPU frame {} ms against {} at the same tick in {baseline} ({:.2}×), its \
                 phases {least:.2}× to {most:.2}×{on_core}. Ticks {} to {} of its fight read their CPU frame \
                 {SLOWER}× their tick's there or more on {} of {} frames, {} on a level-1 core.",
                ms(frame),
                ms(usual),
                frame / usual,
                window.first_tick,
                window.last_tick,
                window.slower,
                window.frames,
                window.level_one
            ));
        }
        match &self.recurring {
            Some(recurring) => text.push_str(&format!(
                " The worst frame that recurs: {} ms at tick {} (r{}), read {} to {} within {} ticks of it \
                 elsewhere, {}.",
                ms(recurring.value),
                recurring.tick,
                recurring.round,
                ms(recurring.elsewhere.0),
                ms(recurring.elsewhere.1),
                self.near,
                against(recurring.value, translated)
            )),
            None => text.push_str(" No frame of the phase recurs."),
        }
        text
    }
}

/// "under its line" or "**over** its line by 0.012", `value` in µs against `translated` in ms.
fn against(value: f64, translated: Option<f64>) -> String {
    match translated {
        Some(line) if value / 1000.0 > line => format!("**over** its line by {}", ms(value - line * 1000.0)),
        Some(_) => "under its line".to_owned(),
        None => "its line not measured".to_owned(),
    }
}

/// One traced frame of a counted round, restart frames left out.
struct Frame {
    round: u32,
    phase: String,
    fight: u64,
    tick: u64,
    steps: Option<u64>,
    value: f64,
    cpu: Option<f64>,
    on_core: Option<f64>,
    main: Vec<Option<f64>>,
    core: Option<u32>,
}

/// The one-off, where `row`'s worst frame in `phase` of round `round` (the figure the line read) recurs nowhere
/// else; `None` where it recurs or the trace can't tell.
pub(super) fn one_off(rounds: &Rounds, phase: &str, row: &str, round: u32) -> Option<OneOff> {
    let columns = COLUMNS.iter().find(|(name, _)| *name == row)?.1;
    // The rounds a worst frame is read on (`translated::each_round`'s rule), with a trace.
    let counted: Vec<&Round> =
        rounds.rounds.iter().filter(|round| !round.void() && round.trace.is_some()).collect();
    let frames: Vec<Frame> = counted
        .iter()
        .flat_map(|round| frames(round.round, round.trace.as_deref().unwrap_or_default(), columns))
        .collect();
    let mut at_tick: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (index, frame) in frames.iter().enumerate() {
        at_tick.entry(frame.tick).or_default().push(index);
    }
    // The unit's steps a frame, the most its frames take: the ticks a frame apart.
    let steps = frames.iter().filter_map(|frame| frame.steps).max().unwrap_or(1).max(1);
    let near = NEAR * steps;
    let playthrough = |index: usize| (frames[index].round, frames[index].phase.as_str(), frames[index].fight);
    // Another playthrough's readings of a frame's tick, give or take `near`.
    let witnesses = |index: usize| {
        let tick = frames[index].tick;
        at_tick
            .range(tick.saturating_sub(near)..=tick + near)
            .flat_map(|(_, at)| at.iter().copied())
            .filter(move |&other| playthrough(other) != playthrough(index))
    };
    let recurs =
        |index: usize| witnesses(index).any(|other| frames[other].value >= RECURS * frames[index].value);
    // The frames each counted round's row read: none over its logged worst, and its worst.
    let logged = |round: u32| {
        let round = counted.iter().find(|counted| counted.round == round)?;
        match round.log.timed(phase, row)? {
            Entry::Read(timed) => Some((timed.worst, timed.worst_tick)),
            Entry::NotExercised => None,
        }
    };
    let judged = |index: &usize| {
        let frame = &frames[*index];
        frame.phase == phase
            && logged(frame.round).is_some_and(|(worst, _)| frame.value <= worst + ROUNDING_US)
    };
    let (logged_worst, tick) = logged(round)?;
    let worst = (0..frames.len())
        .filter(judged)
        .filter(|&index| frames[index].round == round && tick.is_none_or(|tick| frames[index].tick == tick))
        .max_by(|&a, &b| frames[a].value.total_cmp(&frames[b].value))?;
    // A trace whose frame there isn't the row's worst (two whole-µs columns truncated at most) is another run's.
    if frames[worst].value < logged_worst - 2.0 * ROUNDING_US
        || witnesses(worst).next().is_none()
        || recurs(worst)
    {
        return None;
    }
    let mut elsewhere: BTreeMap<(u32, &str, u64), f64> = BTreeMap::new();
    for other in witnesses(worst) {
        let most = elsewhere.entry(playthrough(other)).or_insert(0.0);
        *most = most.max(frames[other].value);
    }
    let mut candidates: Vec<usize> = (0..frames.len()).filter(judged).collect();
    candidates.sort_by(|&a, &b| frames[b].value.total_cmp(&frames[a].value));
    let recurring = candidates.into_iter().find(|&index| recurs(index)).map(|index| {
        // The readings that make it recur.
        let values: Vec<f64> = witnesses(index)
            .map(|other| frames[other].value)
            .filter(|&value| value >= RECURS * frames[index].value)
            .collect();
        Recurring {
            tick: frames[index].tick,
            round: frames[index].round,
            value: frames[index].value,
            elsewhere: (
                values.iter().copied().fold(f64::INFINITY, f64::min),
                values.iter().copied().fold(0.0, f64::max),
            ),
        }
    });
    // The same tick in another playthrough of the frame's phase (its other fights and rounds), for the
    // disturbance's medians: a phase's frame costs differ (the GPU phase's CPU frame reads its timings back). With
    // none, the other phases but the cold one.
    let same_tick = |index: usize| {
        let (frames, at_tick) = (&frames, &at_tick);
        let others = move || {
            at_tick[&frames[index].tick]
                .iter()
                .copied()
                .filter(move |&other| playthrough(other) != playthrough(index))
        };
        let alike = others().any(|other| frames[other].phase == frames[index].phase);
        others().filter(move |&other| {
            if alike { frames[other].phase == frames[index].phase } else { frames[other].phase != COLD }
        })
    };
    let frame = &frames[worst];
    Some(OneOff {
        tick: frame.tick,
        round: frame.round,
        phase: phase.to_owned(),
        value: frame.value,
        near,
        elsewhere: elsewhere
            .into_iter()
            .map(|((round, phase, fight), value)| (round, phase.to_owned(), fight, value))
            .collect(),
        fights: frames.iter().any(|frame| frame.fight > 0),
        disturbance: disturbance(&frames, worst, &same_tick),
        recurring,
    })
}

/// The main thread at the one-off frame `at` against its tick elsewhere, and the window around it; `None` where the
/// trace has no CPU frame there.
fn disturbance<I: Iterator<Item = usize>>(
    frames: &[Frame],
    at: usize,
    others: &impl Fn(usize) -> I,
) -> Option<Disturbance> {
    // A frame's reading of one column over the same tick's median elsewhere.
    let ratio = |index: usize, read: &dyn Fn(&Frame) -> Option<f64>| {
        let usual = median(others(index).filter_map(|other| read(&frames[other])).collect());
        (usual > 0.0).then_some((read(&frames[index])?, usual))
    };
    let cpu = ratio(at, &|frame| frame.cpu)?;
    let phases: Vec<f64> = (0..MAIN_THREAD.len())
        .filter_map(|column| ratio(at, &|frame| frame.main[column]).map(|(value, usual)| value / usual))
        .collect();
    let least = phases.iter().copied().fold(f64::INFINITY, f64::min);
    let most = phases.iter().copied().fold(0.0, f64::max);
    let on_core = ratio(at, &|frame| frame.on_core).map(|(value, usual)| value / usual);
    // The fight's frames in order, and the run of slower ones around the frame, through gaps of up to GAP.
    let (round, phase, fight) = (frames[at].round, &frames[at].phase, frames[at].fight);
    let order: Vec<usize> = (0..frames.len())
        .filter(|&index| {
            let frame = &frames[index];
            frame.round == round && frame.phase == *phase && frame.fight == fight
        })
        .collect();
    let here = order.iter().position(|&index| index == at)?;
    let slower =
        |index: usize| ratio(index, &|frame| frame.cpu).is_some_and(|(value, usual)| value >= SLOWER * usual);
    let reach = |steps: &mut dyn Iterator<Item = usize>| {
        let (mut last, mut missed) = (here, 0);
        for step in steps {
            if slower(order[step]) {
                (last, missed) = (step, 0);
            } else if missed == GAP {
                break;
            } else {
                missed += 1;
            }
        }
        last
    };
    let first = reach(&mut (0..here).rev());
    let last = reach(&mut (here + 1..order.len()));
    let span = &order[first..=last];
    let same_phase = others(at).any(|other| frames[other].phase == frames[at].phase);
    Some(Disturbance {
        same_phase,
        cpu,
        phases: if phases.is_empty() { (cpu.0 / cpu.1, cpu.0 / cpu.1) } else { (least, most) },
        on_core,
        window: Window {
            first_tick: frames[span[0]].tick,
            last_tick: frames[span[span.len() - 1]].tick,
            frames: span.len(),
            slower: span.iter().filter(|&&index| slower(index)).count(),
            level_one: span.iter().filter(|&&index| frames[index].core.is_some_and(|core| core >= 1)).count(),
        },
    })
}

/// A trace's frames, those that started a fight over left out, as the rows leave them out: each with its row's
/// reading (the sum of `columns`, a frame missing one left out too), its CPU frame and main-thread phases.
fn frames(round: u32, trace: &str, columns: &[&str]) -> Vec<Frame> {
    let mut lines = trace.lines();
    let Some(header) = lines.next() else { return Vec::new() };
    let names: Vec<&str> = header.split(',').collect();
    // A name's first column: the trace repeats a few (`joints`, `mesh_pool`), the first the older.
    let at = |name: &str| names.iter().position(|&column| column == name);
    let (Some(phase_at), Some(tick_at)) = (at("phase"), at("tick")) else { return Vec::new() };
    let row_at: Option<Vec<usize>> = columns.iter().map(|&name| at(name)).collect();
    let Some(row_at) = row_at else { return Vec::new() };
    let (restart_at, cpu_at, on_core_at, core_at) = (at("restart"), at("cpu"), at("cpu_on_core"), at("core"));
    let (fight_at, steps_at) = (at("fight"), at("steps"));
    let main_at: Vec<Option<usize>> = MAIN_THREAD.iter().map(|&name| at(name)).collect();
    lines
        .filter_map(|line| {
            let cells: Vec<&str> = line.split(',').collect();
            let number = |at: Option<usize>| cells.get(at?)?.parse::<f64>().ok();
            if number(restart_at).is_some_and(|restart| restart > 0.0) {
                return None;
            }
            let value = row_at.iter().map(|&at| number(Some(at))).sum::<Option<f64>>()?;
            Some(Frame {
                round,
                phase: (*cells.get(phase_at)?).to_owned(),
                fight: fight_at.and_then(|at| cells.get(at)?.parse().ok()).unwrap_or(0),
                tick: cells.get(tick_at)?.parse().ok()?,
                steps: steps_at.and_then(|at| cells.get(at)?.parse().ok()),
                value,
                cpu: number(cpu_at),
                on_core: number(on_core_at),
                main: main_at.iter().map(|&at| number(at)).collect(),
                core: core_at.and_then(|at| cells.get(at)?.parse().ok()),
            })
        })
        .collect()
}
