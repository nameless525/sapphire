//! The lines as judged on the Mac Studio (M6 B10): with `--reference`, every budgeted row of every unit, judged
//! at its line through the reference's factor (`scale::reference`; docs/m6-plan.md §1, "Judged on the Mac
//! Studio"). The factor is the Mac Studio's reading of the row at an anchor over the MacBook's, so the translated
//! line keeps the distance the MacBook's line set.
//!
//! - **The line** is the exit test's own where one states it (M6 Z3): a run's `lines` (11.4 ms for the district
//!   fight on Desktop-High, where the bench's budget says 12; what a storm adds; the rows exit tests 12 and 14
//!   name) and, with `proposals`, each of M6's new rows ([`NEW_ROWS`]) at that many times its proposal. Otherwise it
//!   is the bench's budget, spec §3's row as written.
//! - **An exit test's line is read on each valid round, of which it needs two** (M6 Z3): one over it fails, and one
//!   valid round alone proves nothing. Every other line is read as the verdicts read it, on the round with the
//!   least p95.
//! - **The figure** is of valid rounds only, a pass row's on its frames with no upload in flight where the backend
//!   overlaps its passes, and the prepasses and shadows as one depth-only row there. Every row is read at p95; one
//!   the reference holds a worst frame for is read at its worst frame too (exit test 4's tails): the worst of every
//!   valid round, since a tail in any of them is a tail (M6 Z3).
//! - **A fight's restart** (M6 B3's row) is judged against exit test 4's 1 ms at the worst restart of every valid
//!   round, through the unit's own restart figure, or the district fight's, borrowed, where it has none (M6 B0).
//! - **A factor not measured** (the Mac Studio's side of its figure empty) judges nothing, and nor does a row with
//!   no factor at all; both say so.
//! - **The floor:** where a budget's figure passes its translated line by less than the row's spread between the
//!   rounds the verdict reads from (at least two), another round could have read it over: "below this Mac's
//!   floor", which fails nothing and passes nothing.
//! - **An over** is always an over, whatever the spread. It fails the report, as a verdict's fail does.
//! - **A line left unproven fails the report too** (M6 Z3): an exit test's with fewer than two valid rounds, and
//!   the whole section where it judged nothing at all, which a reference with no Mac Studio figure does.
//! - **A one-off worst frame is labelled** (M6 B10d): a worst frame over its line that no other reading of its
//!   tick (give or take two frames) repeats, in the unit's other fights, phases or counted rounds, reads "one-off
//!   at tick N", with the worst frame that does recur beside it and whether that one is over (`recurrence`). The
//!   verdict stands: the label is for the reader, and the exit test's judgement is the orchestrator's.
//! - **The tally** closes the section: how many rows were judged, over, below the floor, unproven, not measured and
//!   without a factor.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::recurrence::{self, OneOff};
use super::studio::RESTART;
use super::verdict::{DEPTH_ONLY, DEPTH_ROWS};
use super::{Inputs, Rounds, gather, ms, read_traces, spread, title};
use crate::scale::log::Entry;
use crate::scale::manifest::{Run, Stated, Unit};
use crate::scale::reference::{Factor, How, Key, Percentile, Reference};
use crate::scale::status::Status;

/// The rows M6 added with only a proposal in spec §3.2 and §3.3, which a run's `proposals` holds to it (M6 Z3): the
/// GPU's at that many times their proposal, the CPU's at 1.0, as exit test 11 says ("each within its proposal"). On
/// the phones rain, snow and light beams draw in the main pass, so there their cost is `gpu main`'s, judged there.
const NEW_ROWS: [&str; 10] = [
    "field cull",
    "physical animation",
    "water twin",
    "gpu eye adaptation",
    "gpu precipitation",
    "gpu beams",
    "gpu ssr",
    "gpu planar",
    "gpu froxels",
    "gpu skinning",
];

/// The valid rounds an exit test's line needs.
const ROUNDS: usize = 2;

/// Exit test 4's restart line in ms (docs/m6-plan.md §1, a proposal): no frame holds more than 1 ms of a fight's
/// restart, read at the restart row's worst (M6 B3).
const RESTART_MS: f64 = 1.0;

/// Whose restart a fight with no restart figure of its own takes its factor from: every fight restarts the same
/// way (the stage tearing the scenario down and making it again), and B0 read the district fight's at v0.2.0.
const RESTART_FROM: &str = "district-fight";

/// One row of a unit, at one percentile, judged.
#[derive(Debug, PartialEq)]
struct Line {
    row: String,
    at: Percentile,
    /// The line as written, in ms: an exit test's, or the bench's budget.
    line: f64,
    /// What states it, where the bench's budget doesn't: "exit test 2".
    stated: Option<String>,
    /// The factor's text, as the table prints it.
    factor: String,
    /// The translated line, in ms, where the factor is measured.
    translated: Option<f64>,
    /// The figure, in ms, and the round it's from; none where no round counts.
    figure: Option<(f64, u32)>,
    /// Whether it's the frames with no upload in flight.
    quiet: bool,
    verdict: Verdict,
    /// A worst frame over its line that recurs nowhere else (M6 B10d): labelled, its verdict unchanged.
    one_off: Option<OneOff>,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Pass,
    /// Over its translated line by this many ms.
    Over(f64),
    /// Nearer its translated line than the rounds' spread, in ms.
    BelowFloor(f64),
    /// An exit test's line with this many valid rounds, fewer than it needs.
    Unproven(usize),
    NotMeasured,
    NoFactor,
    /// A probe's line where its subject didn't draw (`seen`): its time prices nothing, so it fails, whatever it read.
    NotSeen,
}

impl Verdict {
    fn text(&self) -> String {
        match self {
            Self::Pass => "pass".to_owned(),
            Self::Over(by) => format!("**over** by {}", ms(by * 1000.0)),
            Self::BelowFloor(spread) => {
                format!(
                    "below this Mac's floor (passes by less than its rounds' spread, {})",
                    ms(spread * 1000.0)
                )
            }
            Self::Unproven(0) => "**not judged:** no valid round".to_owned(),
            Self::Unproven(_) => "**not judged:** one valid round, and it needs two".to_owned(),
            Self::NotMeasured => "factor not measured".to_owned(),
            Self::NoFactor => "no factor: the MacBook read nothing this row can take".to_owned(),
            Self::NotSeen => "**fail:** not seen, its subject didn't draw".to_owned(),
        }
    }
}

/// The section: a table of every unit's judged rows on each tier, and a failure for each over or unproven.
pub(super) fn section(
    out: &mut String,
    failures: &mut Vec<String>,
    inputs: &Inputs<'_>,
    reference: &Reference,
    units: &[Unit],
    statuses: &BTreeMap<&str, Option<Status>>,
) {
    let manifest = inputs.manifest;
    let _ = writeln!(out, "## Judged on the Mac Studio\n");
    let anchors: Vec<String> =
        reference.anchors.iter().map(|anchor| format!("{} ({})", anchor.commit, anchor.about)).collect();
    let _ = writeln!(
        out,
        "Each row's line as written (the exit test's own, named, where one states it; else the bench's budget) \
         times its factor, the Mac Studio's reading of the row at an anchor over the MacBook's (docs/m6-plan.md \
         §1, \"Judged on the Mac Studio\"), against p95, and against the worst frame of every valid round where \
         the reference holds one. An exit test's line is read on each valid round, the highest shown, and needs \
         two; a budget's on the round with the least p95. A factor is the row's own, else its class's, else its \
         frame row's, else borrowed from the unit named; anchors, preferred first: {}. A factor not measured \
         judges nothing. Where a budget's figure passes its translated line by less than its rounds' spread, it is \
         below this Mac's floor and judges nothing; an over is always an over. On the phones rain, snow and light \
         beams draw in the main pass, so `gpu main` is where their cost is judged. A worst frame over its line \
         that no other reading of its tick repeats (its tick, give or take two frames, in the unit's other \
         fights, phases and counted rounds, none reading two-thirds of it, from the trace) is labelled a one-off, \
         with the worst frame that does recur beside it and whether that one is over its line; the label is for \
         the reader and changes no verdict, and the exit test's judgement stays the orchestrator's. Times in ms.\n",
        anchors.join("; ")
    );
    let _ = writeln!(out, "| Tier | Unit | Row | At | Line | Factor | Translated | Figure | Verdict |");
    let _ = writeln!(out, "|---|---|---|---|---|---|---|---|---|");
    let mut tally = Tally::default();
    let mut unproven = Vec::new();
    let mut one_offs = Vec::new();
    for (tier_index, tier) in manifest.tiers.iter().enumerate() {
        for (run_index, run) in manifest.runs.iter().enumerate() {
            if !run.on(&tier.name) || !run.devices.is_empty() || !run.timed {
                continue;
            }
            let read = |variant| {
                let mut rounds = gather(inputs, units, statuses, run_index, tier_index, variant);
                read_traces(&mut rounds, inputs.logs, run, tier, variant);
                rounds
            };
            let mut judged: Vec<(Option<&str>, Vec<Line>)> = Vec::new();
            // A probe whose subject didn't draw fails on its lines too (its note says why, and fails the report).
            let counted = super::companion(inputs, units, statuses, run, tier);
            let blind;
            if run.variants.is_empty() {
                let rounds = read(None);
                blind = !super::not_seen(run, tier, &[("", &rounds)], None).is_empty();
                judged.push((None, judge(&rounds, reference, run, None, &tier.name)));
            } else {
                let arms: Vec<Rounds> = (0..run.variants.len()).map(|variant| read(Some(variant))).collect();
                let named: Vec<(&str, &Rounds)> =
                    run.variants.iter().map(|variant| variant.name.as_str()).zip(&arms).collect();
                blind = !super::not_seen(run, tier, &named, counted.as_ref()).is_empty();
                for (variant, rounds) in run.variants.iter().zip(&arms) {
                    let arm = Some(variant.name.as_str());
                    judged.push((arm, judge(rounds, reference, run, arm, &tier.name)));
                }
                judged.push((None, judge_differences(&arms, reference, run, &tier.name)));
            }
            for (arm, lines) in judged {
                let unit =
                    arm.map_or_else(|| format!("`{}`", run.name), |arm| format!("`{}` {arm}", run.name));
                for mut line in lines {
                    if blind && matches!(line.verdict, Verdict::Pass | Verdict::BelowFloor(_)) {
                        line.verdict = Verdict::NotSeen;
                    }
                    tally.count(&line.verdict);
                    print(out, failures, &mut unproven, &tier.name, &unit, &line);
                    if let Some(one_off) = &line.one_off {
                        one_offs.push(format!(
                            "- {} {unit} {}: {}",
                            title(&tier.name),
                            line.row,
                            one_off.detail(line.translated)
                        ));
                    }
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "\n**Tally:** {} judged ({} pass, {} over), {} below this Mac's floor, {} not seen, {} an exit test's and \
         unproven, {} factor not measured, {} no factor.",
        tally.pass + tally.over,
        tally.pass,
        tally.over,
        tally.below_floor,
        tally.not_seen,
        tally.unproven,
        tally.not_measured,
        tally.no_factor
    );
    let _ = writeln!(out);
    if !one_offs.is_empty() {
        let _ = writeln!(
            out,
            "**One-off worst frames** (M6 B10d), each over its line and read nowhere else at or near its tick; \
             each row's verdict stands:\n\n{}\n",
            one_offs.join("\n")
        );
    }
    if tally.pass + tally.over + tally.below_floor + tally.not_seen == 0 {
        // Nothing was judged: the one line that says why, never a pass.
        let _ = writeln!(
            out,
            "**Not judged:** no line here was read against a measured factor, so nothing passed. The reference \
             needs the Mac Studio's side of its figures (`studio`) and the batch its rounds.\n"
        );
        failures
            .push("judged on the Mac Studio: not judged, no line was read against a measured factor".into());
    } else {
        failures.extend(unproven);
    }
}

/// One line of the table, and its failure: an over's, or what an unproven exit test's line lacks.
fn print(
    out: &mut String,
    failures: &mut Vec<String>,
    unproven: &mut Vec<String>,
    tier: &str,
    unit: &str,
    line: &Line,
) {
    let figure = line.figure.map_or_else(
        || "none".to_owned(),
        |(figure, round)| {
            let quiet = if line.quiet { ", no upload in flight" } else { "" };
            let sign = if figure < 0.0 { "−" } else { "" };
            format!("{sign}{} (r{round}{quiet})", ms(figure.abs() * 1000.0))
        },
    );
    let translated = line.translated.map_or_else(|| "—".to_owned(), |t| ms(t * 1000.0));
    let stated = line.stated.as_ref().map_or_else(String::new, |stated| format!(" ({stated})"));
    let label = line
        .one_off
        .as_ref()
        .map_or_else(String::new, |one_off| format!("; {}", one_off.label(line.translated)));
    let _ = writeln!(
        out,
        "| {} | {unit} | {} | {} | {}{stated} | {} | {translated} | {figure} | {}{label} |",
        title(tier),
        line.row,
        line.at.name(),
        ms(line.line * 1000.0),
        line.factor,
        line.verdict.text()
    );
    let what = format!("{} {} on {tier}", unit.replace('`', ""), line.row);
    match line.verdict {
        Verdict::Over(by) => failures.push(format!(
            "{what}: {} {} ms over its translated line {translated} ms by {}{}",
            line.at.name(),
            line.figure.map_or_else(String::new, |(figure, _)| ms(figure * 1000.0)),
            ms(by * 1000.0),
            line.one_off.as_ref().map_or_else(String::new, |one_off| format!(
                " (one-off at tick {}, r{})",
                one_off.tick, one_off.round
            ))
        )),
        Verdict::Unproven(rounds) => unproven.push(format!(
            "{what}: {} valid round(s), and {} needs two",
            rounds,
            line.stated.as_deref().unwrap_or("its line")
        )),
        // An exit test's line, or a proposal's, that no measured factor reads is not judged, never passed over (M6
        // Z3): B0 leaving one row's `studio` out mustn't let a run read 13 ms against 11.4 in silence.
        Verdict::NotMeasured | Verdict::NoFactor => {
            if let Some(stated) = &line.stated {
                let why =
                    if line.verdict == Verdict::NotMeasured { "factor not measured" } else { "no factor" };
                unproven.push(format!("{what}: not judged, {why} for {stated}"));
            }
        }
        _ => {}
    }
}

/// The section's closing count of its rows by verdict.
#[derive(Debug, Default, PartialEq)]
struct Tally {
    pass: usize,
    over: usize,
    below_floor: usize,
    unproven: usize,
    not_measured: usize,
    no_factor: usize,
    not_seen: usize,
}

impl Tally {
    fn count(&mut self, verdict: &Verdict) {
        let count = match verdict {
            Verdict::Pass => &mut self.pass,
            Verdict::Over(_) => &mut self.over,
            Verdict::BelowFloor(_) => &mut self.below_floor,
            Verdict::Unproven(_) => &mut self.unproven,
            Verdict::NotMeasured => &mut self.not_measured,
            Verdict::NoFactor => &mut self.no_factor,
            Verdict::NotSeen => &mut self.not_seen,
        };
        *count += 1;
    }
}

/// A line a row is held to: its ms as written, what states it where an exit test does, and the rule it's read by.
struct Held {
    ms: f64,
    stated: Option<String>,
}

impl Held {
    fn stated(line: &Stated, tier: &str) -> Option<Self> {
        let times = if line.times == 1.0 { String::new() } else { format!("{}× its rows, ", line.times) };
        Some(Self { ms: line.on(tier)?, stated: Some(format!("{times}exit test {}", line.test)) })
    }
}

/// Every judged row of a unit's rounds, in the `cpu` and `gpu` phases: the rows its exit tests state a line for,
/// M6's new rows where it holds them to their proposals, and every other budgeted row, as the verdicts take them.
fn judge(rounds: &Rounds, reference: &Reference, run: &Run, arm: Option<&str>, tier: &str) -> Vec<Line> {
    let overlaps = rounds.overlaps();
    let stated = |row: &str| {
        run.lines
            .iter()
            .filter(|line| line.less.is_none() && line.row == row)
            .find(|line| line.arm.is_none() || line.arm.as_deref() == arm)
            .and_then(|line| Held::stated(line, tier))
    };
    let mut keys: Vec<(String, String, Held)> = Vec::new();
    for ((phase, row), entry) in rounds.rounds.iter().flat_map(|round| &round.log.timed) {
        let depth = phase == "gpu"
            && (overlaps && DEPTH_ROWS.contains(&row.as_str()) || !overlaps && row == DEPTH_ONLY);
        let Entry::Read(timed) = entry else { continue };
        if phase != "cpu" && phase != "gpu" || depth || keys.iter().any(|(p, r, _)| p == phase && r == row) {
            continue;
        }
        let proposal = run
            .proposals
            .zip(timed.proposed.filter(|proposed| *proposed > 0.0))
            .filter(|_| NEW_ROWS.contains(&row.as_str()))
            .map(|(times, proposed)| {
                let times = if phase == "cpu" { 1.0 } else { times };
                Held { ms: proposed / 1000.0 * times, stated: Some(format!("{times}× its proposal")) }
            });
        let budget = || timed.budget.map(|budget| Held { ms: budget / 1000.0, stated: None });
        if let Some(held) = stated(row).or(proposal).or_else(budget) {
            keys.push((phase.clone(), row.clone(), held));
        }
    }
    // A line an exit test states for a row no round read: said, never passed over.
    for line in &run.lines {
        let here = line.less.is_none() && (line.arm.is_none() || line.arm.as_deref() == arm);
        if here && !keys.iter().any(|(_, row, _)| *row == line.row) {
            let phase = if line.row.starts_with("gpu ") { "gpu" } else { "cpu" };
            keys.extend(Held::stated(line, tier).map(|held| (phase.to_owned(), line.row.clone(), held)));
        }
    }
    let mut lines = Vec::new();
    for (phase, row, held) in keys {
        let key = |at| Key { run: &run.name, arm, tier, row: &row, at };
        let quiet = overlaps && phase == "gpu" && row != "gpu frame";
        for at in [Percentile::P95, Percentile::Worst] {
            // The no-upload reading has no worst frame, and only a row with one of its own is read there.
            if at == Percentile::Worst
                && (quiet || reference.factor(key(at)).is_none_or(|factor| factor.how != How::Own))
            {
                continue;
            }
            let each = each_round(rounds, &phase, &row, at, quiet);
            let mut judged = line(&row, at, &held, reference.factor(key(at)), &each, quiet);
            // A worst frame over its line is labelled where it recurs nowhere else (M6 B10d); its verdict stands.
            if let Some(judged) = &mut judged
                && at == Percentile::Worst
                && matches!(judged.verdict, Verdict::Over(_))
                && let Some((_, round)) = judged.figure
            {
                judged.one_off = recurrence::one_off(rounds, &phase, &row, round);
            }
            lines.extend(judged);
        }
    }
    // The restart row (M6 B3), a fight's (a run that replays a scenario, which it makes again when it ends; a walk's
    // lap reads a restart of a few tenths of a µs): its restarts' own time at the worst of every valid round, against
    // exit test 4's line, through the unit's own restart figure or the district fight's.
    let replays = run.args.iter().any(|arg| arg == "--replay");
    if replays && run.phases > 1 {
        let held = Held { ms: RESTART_MS, stated: Some("exit test 4".to_owned()) };
        let key = Key { run: &run.name, arm, tier, row: RESTART, at: Percentile::Worst };
        let factor = reference.factor(key).or_else(|| {
            let lent = reference.factor(Key { run: RESTART_FROM, arm: None, ..key })?;
            Some(Factor {
                how: How::Borrowed { from: RESTART_FROM, tier: None, how: Box::new(lent.how) },
                ..lent
            })
        });
        let each: Vec<(u32, f64)> = rounds
            .rounds
            .iter()
            .filter(|round| !round.void())
            .filter_map(|round| Some((round.round, round.restart()? / 1000.0)))
            .collect();
        lines.extend(line(RESTART, Percentile::Worst, &held, factor, &each, false));
    }
    lines
}

/// The lines stated on what one arm adds to another, each round's difference read in that round alone.
fn judge_differences(arms: &[Rounds], reference: &Reference, run: &Run, tier: &str) -> Vec<Line> {
    let find = |name: &Option<String>| {
        let at = run.variants.iter().position(|variant| Some(&variant.name) == name.as_ref())?;
        arms.get(at)
    };
    let mut lines = Vec::new();
    for stated in &run.lines {
        let (Some(arm), Some(less), Some(held)) =
            (find(&stated.arm), find(&stated.less), Held::stated(stated, tier))
        else {
            continue;
        };
        let phase = if stated.row.starts_with("gpu ") { "gpu" } else { "cpu" };
        let quiet = phase == "gpu" && stated.row != "gpu frame" && arm.overlaps();
        let read = |rounds: &Rounds| each_round(rounds, phase, &stated.row, Percentile::P95, quiet);
        // A row the arm it's read against never exercised cost nothing in it: a storm with no world effects runs no
        // effects pass. The arm itself must draw it, or nothing is judged.
        let idle = less.rounds.iter().filter(|round| {
            round.valid(phase) && matches!(round.log.timed(phase, &stated.row), Some(Entry::NotExercised))
        });
        let off: Vec<(u32, f64)> =
            read(less).into_iter().chain(idle.map(|round| (round.round, 0.0))).collect();
        let each: Vec<(u32, f64)> = read(arm)
            .into_iter()
            .filter_map(|(round, on)| Some((round, on - off.iter().find(|(r, _)| *r == round)?.1)))
            .collect();
        let row = format!(
            "{}, {} less {}",
            stated.row,
            stated.arm.as_deref().unwrap_or_default(),
            stated.less.as_deref().unwrap_or_default()
        );
        let key = Key { run: &run.name, arm: None, tier, row: &stated.row, at: Percentile::P95 };
        lines.extend(line(&row, Percentile::P95, &held, reference.factor(key), &each, quiet));
    }
    lines
}

/// One row judged: `each` valid round's figure in ms against its line through `factor`. `None` for a budget with
/// no round to read, which the verdicts leave unjudged.
fn line(
    row: &str,
    at: Percentile,
    held: &Held,
    factor: Option<Factor<'_>>,
    each: &[(u32, f64)],
    quiet: bool,
) -> Option<Line> {
    // An exit test's line is read on every valid round, so its figure is the highest of them, as a worst frame's
    // always is; a budget's is the least round's, so over its line every valid round is over.
    let highest = held.stated.is_some() || at == Percentile::Worst;
    let figure = each
        .iter()
        .copied()
        .reduce(|a, b| {
            let further = if highest { b.1 > a.1 } else { b.1 < a.1 };
            if further { b } else { a }
        })
        .map(|(round, figure)| (figure, round));
    if figure.is_none() && held.stated.is_none() {
        return None;
    }
    let translated = factor.as_ref().and_then(Factor::value).map(|value| held.ms * value);
    let values: Vec<f64> = each.iter().map(|(_, value)| *value).collect();
    let verdict = match (&factor, translated, figure) {
        (None, ..) => Verdict::NoFactor,
        (Some(_), None, _) => Verdict::NotMeasured,
        (Some(_), Some(translated), Some((figure, _))) if figure > translated => {
            Verdict::Over(figure - translated)
        }
        _ if held.stated.is_some() && each.len() < ROUNDS => Verdict::Unproven(each.len()),
        (Some(_), Some(translated), Some((figure, _))) => match spread(&values) {
            Some(spread) if held.stated.is_none() && translated - figure <= spread => {
                Verdict::BelowFloor(spread)
            }
            _ => Verdict::Pass,
        },
        (Some(_), Some(_), None) => Verdict::Unproven(0),
    };
    Some(Line {
        row: row.to_owned(),
        at,
        line: held.ms,
        stated: held.stated.clone(),
        factor: factor.as_ref().map_or_else(|| "none".to_owned(), factor_text),
        translated,
        figure,
        quiet,
        verdict,
        one_off: None,
    })
}

/// The row's figure at `at` in ms on each round that counts for it: every valid round of a GPU row's, and of a CPU
/// row's every round but one a busy machine voids; a pass row (`quiet`) on its frames with no upload in flight; and
/// a worst frame in rounds valid on the GPU too, since a machine whose display beat into a round wasn't quiet
/// (docs/m6-plan.md §1), which a tail can't be told from.
fn each_round(rounds: &Rounds, phase: &str, row: &str, at: Percentile, quiet: bool) -> Vec<(u32, f64)> {
    let figure = |round: &super::Round| {
        if quiet {
            return Rounds::quiet_in(round, phase, row).map(|quiet| quiet.p95);
        }
        let counts = if at == Percentile::Worst { !round.void() } else { round.valid(phase) };
        match round.log.timed(phase, row) {
            Some(Entry::Read(timed)) if counts => Some(match at {
                Percentile::P50 => timed.p50,
                Percentile::P95 => timed.p95,
                Percentile::Worst => timed.worst,
            }),
            _ => None,
        }
    };
    rounds
        .rounds
        .iter()
        .filter_map(|round| {
            let us = figure(round)?;
            (us.is_finite() && us >= 0.0).then_some((round.round, us / 1000.0))
        })
        .collect()
}

/// "0.312, its own at 4cf2a9c84"; "not measured, the `gpu frame`'s (MacBook 11.360 at 4cf2a9c84)".
fn factor_text(factor: &Factor<'_>) -> String {
    fn how_text(how: &How<'_>) -> String {
        match how {
            How::Own => "its own".to_owned(),
            How::Frame(frame) => format!("the `{frame}`'s"),
            How::Class(name) => format!("class `{name}`"),
            How::Borrowed { from, tier, how } => format!(
                "borrowed from `{from}`{} ({})",
                tier.map(|tier| format!(" on {}", title(tier))).unwrap_or_default(),
                how_text(how)
            ),
            How::Fallback { from, instead_of, how } => format!(
                "borrowed from `{from}` in place of `{instead_of}`, which has no Mac Studio figure here: weaker, \
                 another unit's frame ({})",
                how_text(how)
            ),
        }
    }
    let at = factor.at.map(|commit| format!(" at {commit}")).unwrap_or_default();
    match factor.value() {
        Some(value) => format!("{value:.3}, {}{at}", how_text(&factor.how)),
        None => format!("not measured, {} (MacBook {:.3}{at})", how_text(&factor.how), factor.macbook),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::super::{Inputs, Round, report};
    use super::*;
    use crate::scale::log::Log;
    use crate::scale::manifest::ScaleBench;

    /// A timed row's line, as the sandbox logs it, in µs.
    fn row(phase: &str, row: &str, [p50, p95, worst]: [f64; 3], budget: u32) -> String {
        format!(
            "x INFO sapphire::sandbox: fight row phase=\"{phase}\" row=\"{row}\" samples=100 p50_us={p50:.1} \
             p95_us={p95:.1} p99_us={worst:.1} worst_us={worst:.1} worst_tick=1 budget_us=Some({budget}) \
             proposed_us=None over_p50=false over_worst=false\n"
        )
    }

    /// The GPU phase's reading, its passes not overlapping, with the display's lock.
    fn reading(lock: f64) -> String {
        format!(
            "x INFO sapphire::sandbox: fight gpu reading phase=\"gpu\" backend=\"metal\" overlaps=false \
             timed_frames=1000 no_upload_frames=800 in_flight_pct=20.0 taa_slow_in_flight_pct=0.0 \
             taa_slow_no_upload_pct=0.0 post_slow_in_flight_pct=0.0 post_slow_no_upload_pct=0.0 slow_frames=100 \
             lock={lock} lock_period_us=16667.0\n"
        )
    }

    /// Rounds of a fight, each its GPU frame (p50, p95, worst, in µs) and its lock, against Desktop-High's 12 ms.
    fn fight(rounds: &[([f64; 3], f64)]) -> Rounds {
        Rounds {
            rounds: (1..)
                .zip(rounds)
                .map(|(round, &(gpu, lock))| {
                    let text = format!("{}{}", row("gpu", "gpu frame", gpu, 12_000), reading(lock));
                    Round { round, log: Log::parse(&text), busy: None, end_load: None, trace: None }
                })
                .collect(),
        }
    }

    fn reference(figures: &str, borrowed: &str) -> Reference {
        Reference::parse(&format!(
            "(type: \"sapphire::testkit::Reference\", version: 1, data: (anchors: [(commit: \"a\", about: \"\", \
             figures: [{figures}])], borrowed: [{borrowed}]))"
        ))
        .unwrap()
    }

    /// A run called `name`, with `fields` beside its own: read as the batch reads its manifest.
    fn unit(name: &str, fields: &str) -> Run {
        batch(name, fields).runs.remove(0)
    }

    /// The batch of [`unit`]'s run alone.
    fn batch(name: &str, fields: &str) -> ScaleBench {
        let text = format!(
            "(type: \"sapphire::testkit::ScaleBench\", version: 1, data: (preset: \"ci\", rounds: 2, \
             sitting_seconds: 600, load_bound: 8.0, tiers: [(name: \"desktop-high\", size: \"2560x1440\", \
             cook: desktop, lap: 100, frames_a_second: 100, startup_seconds: 5)], runs: [(name: \"{name}\", \
             about: \"\", args: [], frames: Count(100), read: [Gpu], {fields})]))"
        );
        ScaleBench::parse(&text).unwrap()
    }

    const FRAME: &str = "(run: \"fight\", tier: \"desktop-high\", row: \"gpu frame\", at: P95, macbook: 10.0, \
                         source: \"a record\", studio: Some(4.0))";

    /// The arithmetic: 12 ms × 4 / 10 is a translated line of 4.8 ms, which 5.0 is over by 0.2 and 4.5 passes.
    #[test]
    fn a_row_is_judged_at_its_line_times_its_factor() {
        let reference = reference(FRAME, "");
        let over = judge(
            &fight(&[([4_000.0, 5_000.0, 6_000.0], 0.05)]),
            &reference,
            &unit("fight", ""),
            None,
            "desktop-high",
        );
        assert_eq!(over.len(), 1);
        let line = &over[0];
        assert_eq!((line.line, line.figure, line.at), (12.0, Some((5.0, 1)), Percentile::P95));
        assert!((line.translated.unwrap() - 4.8).abs() < 1e-9);
        assert!(matches!(line.verdict, Verdict::Over(by) if (by - 0.2).abs() < 1e-9), "{line:?}");
        assert_eq!(line.factor, "0.400, its own at a");
        let pass = judge(
            &fight(&[([4_000.0, 4_500.0, 6_000.0], 0.05)]),
            &reference,
            &unit("fight", ""),
            None,
            "desktop-high",
        );
        assert_eq!(pass[0].verdict, Verdict::Pass);
    }

    /// A factor whose Mac Studio side is empty, and a row with none at all, judge nothing and say why.
    #[test]
    fn a_missing_factor_judges_nothing() {
        let rounds = fight(&[([4_000.0, 5_000.0, 6_000.0], 0.05)]);
        let unmeasured = reference(&FRAME.replace(", studio: Some(4.0)", ""), "");
        let line = &judge(&rounds, &unmeasured, &unit("fight", ""), None, "desktop-high")[0];
        assert_eq!((line.verdict.text(), line.translated), ("factor not measured".to_owned(), None));
        assert_eq!(line.factor, "not measured, its own (MacBook 10.000 at a)");
        let line = &judge(&rounds, &unmeasured, &unit("walk", ""), None, "desktop-high")[0];
        assert_eq!(line.verdict, Verdict::NoFactor);
    }

    /// A fight's restart row is held to exit test 4's 1 ms through the restart's factor (here 7.5 / 7.88): at the
    /// worst of every valid round, B3's row or v0.2.0's one restart, two rounds needed; a fight with no restart
    /// figure of its own takes the district fight's, marked. A timed replay missing its restart fails.
    /// A walk has no such line.
    #[test]
    fn a_fights_restart_is_judged_at_exit_test_4s_line() {
        let restart = |round: u32, lock: f64, b3: Option<f64>, old: f64| {
            let excluded = b3.map_or_else(String::new, |worst| {
                format!(
                    "x INFO sapphire::sandbox: fight excluded phase=\"cpu\" reason=\"restart\" frames=3 \
                     cpu_us_p50=\"900.0\" cpu_us_worst=\"1500.0\" worst_tick=1201 restart_us_p50=\"300.0\" \
                     restart_us_worst=\"{worst}\"\n"
                )
            });
            let phase =
                format!("x INFO sapphire::sandbox: fight phase phase=\"cpu\" frames=1600 restart_us={old}\n");
            let text = format!(
                "{}{}{excluded}{phase}",
                row("gpu", "gpu frame", [1.0, 2.0, 3.0], 12_000),
                reading(lock)
            );
            Round { round, log: Log::parse(&text), busy: None, end_load: None, trace: None }
        };
        let figure = "(run: \"district-fight\", tier: \"desktop-high\", row: \"restart\", at: Worst, macbook: 7.88, \
                      source: \"a record\", studio: Some(7.5))";
        let reference = reference(figure, "");
        let replaying =
            |name: &str| Run { args: vec!["--replay".to_owned(), "a.sreplay".to_owned()], ..unit(name, "") };
        let restart_line = |lines: Vec<Line>| lines.into_iter().find(|line| line.row == RESTART);
        // B3's row read in two valid rounds, the worst 0.9 ms over a line of 1 × 7.5 / 7.88; r3's lock voids it.
        let rounds = Rounds {
            rounds: vec![
                restart(1, 0.05, Some(800.0), 7_500.0),
                restart(2, 0.05, Some(900.0), 7_500.0),
                restart(3, 0.25, Some(5_000.0), 7_500.0),
            ],
        };
        let own =
            restart_line(judge(&rounds, &reference, &replaying("district-fight"), None, "desktop-high"))
                .expect("a restart line");
        assert_eq!((own.line, own.at, own.figure), (1.0, Percentile::Worst, Some((0.9, 2))));
        assert_eq!(own.stated.as_deref(), Some("exit test 4"));
        assert!((own.translated.unwrap() - 7.5 / 7.88).abs() < 1e-9);
        assert_eq!(own.verdict, Verdict::Pass);
        assert_eq!(own.factor, "0.952, its own at a");
        // Another fight borrows the district fight's; v0.2.0's one restart, 7.5 ms, is over it.
        let old = Rounds { rounds: vec![restart(1, 0.05, None, 7_500.0), restart(2, 0.05, None, 7_400.0)] };
        let lent = restart_line(judge(&old, &reference, &replaying("fight-ships"), None, "desktop-high"))
            .expect("a restart line");
        assert_eq!(lent.factor, "0.952, borrowed from `district-fight` (its own) at a");
        assert!(matches!(lent.verdict, Verdict::Over(_)), "{lent:?}");
        // One valid round proves nothing.
        let one = Rounds {
            rounds: vec![restart(1, 0.05, Some(800.0), 7_500.0), restart(2, 0.3, Some(800.0), 7_500.0)],
        };
        let unproven =
            restart_line(judge(&one, &reference, &replaying("district-fight"), None, "desktop-high"));
        assert_eq!(unproven.map(|line| line.verdict), Some(Verdict::Unproven(1)));
        // A walk's lap reads a restart of a few tenths of a µs, and a walk replays nothing: no line.
        let walk = Rounds { rounds: vec![restart(1, 0.05, None, 0.1), restart(2, 0.05, None, 0.1)] };
        assert!(restart_line(judge(&walk, &reference, &unit("tour", ""), None, "desktop-high")).is_none());
        for name in ["district-fight", "fight-ships"] {
            let verdict = |log: &str| {
                let rounds = super::super::tests::rounds(&[log, log]);
                restart_line(judge(&rounds, &reference, &replaying(name), None, "desktop-high"))
                    .unwrap()
                    .verdict
            };
            let read = "x INFO sapphire::sandbox: fight excluded phase=cpu reason=restart frames=2 restart_us_worst=0";
            assert_eq!(verdict(read), Verdict::Pass);
            assert_eq!(verdict(""), Verdict::Unproven(0));
            assert_eq!(verdict(&read.replace("frames=2", "frames=0")), Verdict::Unproven(0));
            assert_eq!(verdict(&read.replace("restart_us_worst=0", "")), Verdict::Unproven(0));
        }
    }

    #[test]
    fn display_lock_excludes_cpu_peaks_and_restarts_but_keeps_cpu_p95() {
        let read = |lock, us| {
            row("cpu", "secondary motion", [us; 3], 500)
                + &row("gpu", "gpu frame", [us; 3], 12000)
                + &reading(lock)
                + &format!(
                    "x INFO sapphire::sandbox: fight excluded phase=cpu reason=restart frames=2 restart_us_worst={us}\n"
                )
        };
        let rounds = super::super::tests::rounds(&[&read(0.04, 300.0), &read(0.631, 1567.4)]);
        let cpu = |at| each_round(&rounds, "cpu", "secondary motion", at, false);
        assert_eq!(cpu(Percentile::P95).len(), 2);
        assert_eq!(cpu(Percentile::Worst), [(1, 0.3)]);
        assert_eq!(each_round(&rounds, "gpu", "gpu frame", Percentile::P95, false), [(1, 0.3)]);
        let mut text = String::new();
        super::super::rounds_table(&mut text, &rounds);
        assert!(
            text.contains("r2 CPU peaks excluded from exit 4 (ms): secondary motion 1.567, restart 1.567"),
            "{text}"
        );
    }

    /// A unit the MacBook never ran is judged through the unit it borrows from, and its factor says so.
    #[test]
    fn a_borrowed_factor_is_marked() {
        let reference =
            reference(FRAME, "(run: \"heavy\", from: \"fight\", why: \"the fight with more effects\")");
        let line = &judge(
            &fight(&[([4_000.0, 4_500.0, 6_000.0], 0.05)]),
            &reference,
            &unit("heavy", ""),
            None,
            "desktop-high",
        )[0];
        assert_eq!(line.factor, "0.400, borrowed from `fight` (its own) at a");
        assert_eq!(line.verdict, Verdict::Pass);
    }

    /// Two valid rounds 0.2 ms apart don't say which side of a line 0.1 ms from the figure they're on; a void
    /// round is no part of the spread, and one valid round has none.
    #[test]
    fn a_figure_nearer_its_line_than_its_rounds_spread_is_below_the_floor() {
        let reference = reference(FRAME, "");
        let rounds = fight(&[
            ([4_000.0, 4_700.0, 6_000.0], 0.05),
            ([4_000.0, 4_900.0, 6_000.0], 0.04),
            ([4_000.0, 9_000.0, 9_500.0], 0.30),
        ]);
        let line = &judge(&rounds, &reference, &unit("fight", ""), None, "desktop-high")[0];
        assert!(
            matches!(line.verdict, Verdict::BelowFloor(spread) if (spread - 0.2).abs() < 1e-9),
            "{line:?}"
        );
        assert!(line.verdict.text().starts_with("below this Mac's floor"));
        // Far from the line, the spread doesn't matter.
        let rounds = fight(&[([4_000.0, 5_100.0, 6_000.0], 0.05), ([4_000.0, 5_200.0, 6_000.0], 0.04)]);
        assert!(matches!(
            judge(&rounds, &reference, &unit("fight", ""), None, "desktop-high")[0].verdict,
            Verdict::Over(_)
        ));
    }

    /// An over is an over whatever the spread: rounds of 4.9 and 5.2 against a translated 4.8 are both over, and the
    /// figure, the lesser, says so; the floor reads only a figure under its line.
    #[test]
    fn a_figure_over_its_line_is_over_whatever_the_spread() {
        let reference = reference(FRAME, "");
        let rounds = fight(&[([4_000.0, 4_900.0, 6_000.0], 0.05), ([4_000.0, 5_200.0, 6_000.0], 0.04)]);
        let line = &judge(&rounds, &reference, &unit("fight", ""), None, "desktop-high")[0];
        assert!(matches!(line.verdict, Verdict::Over(by) if (by - 0.1).abs() < 1e-9), "{line:?}");
    }

    /// Exit test 2's line is 11.4 ms, not the bench's 12, on each of two valid rounds: a factor of 0.4 makes it
    /// 4.56. Both rounds at 11.7 × the factor (4.68) fail, as does 11.3 in one round with 12.6 in the other, which
    /// the least valid round against the budget passed before (M6 Z3).
    #[test]
    fn an_exit_tests_line_holds_on_each_of_two_valid_rounds() {
        let reference = reference(FRAME, "");
        let fight_run = unit("fight", "lines: [(test: 2, row: \"gpu frame\", ms: {\"desktop-high\": 11.4})]");
        let judged = |rounds: &[([f64; 3], f64)]| {
            let mut lines = judge(&fight(rounds), &reference, &fight_run, None, "desktop-high");
            assert_eq!(lines.len(), 1, "the budget's line isn't read beside it: {lines:?}");
            lines.remove(0)
        };
        let at = |p95: f64| [p95 - 100.0, p95, p95 + 100.0];
        let both = judged(&[(at(4_680.0), 0.05), (at(4_680.0), 0.04)]);
        assert!(matches!(both.verdict, Verdict::Over(by) if (by - 0.12).abs() < 1e-9), "{both:?}");
        assert_eq!((both.line, both.stated.as_deref()), (11.4, Some("exit test 2")));
        let one = judged(&[(at(4_520.0), 0.05), (at(5_040.0), 0.04)]);
        assert!(matches!(one.verdict, Verdict::Over(by) if (by - 0.48).abs() < 1e-9), "{one:?}");
        assert_eq!(one.figure, Some((5.04, 2)), "the round that fails is the one named");
        // Under the line, one valid round proves nothing, and two pass however near each other they are.
        let lone = judged(&[(at(4_500.0), 0.05), (at(4_500.0), 0.30)]);
        assert_eq!(lone.verdict, Verdict::Unproven(1));
        assert_eq!(judged(&[]).verdict, Verdict::Unproven(0));
        assert_eq!(judged(&[(at(4_500.0), 0.05), (at(4_550.0), 0.04)]).verdict, Verdict::Pass);
    }

    /// The worst frame is the worst of every valid round: 9.0 ms in the round whose p95 is the higher isn't passed
    /// over for the other's 4.0 (M6 Z3).
    #[test]
    fn a_worst_frame_is_the_worst_of_every_valid_round() {
        let tail = FRAME.replace("P95", "Worst");
        let reference = reference(&format!("{FRAME}, {tail}"), "");
        let rounds = fight(&[
            ([2_000.0, 3_000.0, 4_000.0], 0.05),
            ([2_000.0, 3_100.0, 9_000.0], 0.04),
            ([2_000.0, 3_100.0, 20_000.0], 0.30),
        ]);
        let lines = judge(&rounds, &reference, &unit("fight", ""), None, "desktop-high");
        let worst = lines.iter().find(|line| line.at == Percentile::Worst).expect("a worst frame's line");
        assert_eq!(worst.figure, Some((9.0, 2)));
        assert!(matches!(worst.verdict, Verdict::Over(by) if (by - 4.2).abs() < 1e-9), "{worst:?}");
    }

    /// Two rounds of a fight's secondary motion, its three phases each 40 ticks, every frame 200 µs but where
    /// `frame` says otherwise (round, phase, tick); its CPU frame 1,500 µs in the CPU phase, 2,000 in the GPU's
    /// (which reads its timings back) and 3,000 in the cold one, but where `slow` (round, phase, tick) says the
    /// main thread ran twice as slow, with ticks 22 and 23 of that on a level-1 core. Its log's worst frame is the
    /// trace's, in each phase; the line is 0.5 ms × 0.5 / 1.0, so 0.25 ms (M6 B10d).
    fn springs(frame: &dyn Fn(u32, &str, u64) -> f64, slow: &dyn Fn(u32, &str, u64) -> bool) -> Rounds {
        stepped(1, frame, slow)
    }

    /// [`springs`] at `steps` ticks a frame: its frames' ticks are `steps`, `2 × steps` and so on to 40.
    fn stepped(
        steps: u64,
        frame: &dyn Fn(u32, &str, u64) -> f64,
        slow: &dyn Fn(u32, &str, u64) -> bool,
    ) -> Rounds {
        let rounds = (1..).zip(stepped_files(steps, frame, slow)).map(|(round, (log, trace))| Round {
            round,
            log: Log::parse(&log),
            busy: None,
            end_load: None,
            trace: Some(trace),
        });
        Rounds { rounds: rounds.collect() }
    }

    /// The log and the trace of each of [`stepped`]'s rounds, as the runner leaves them.
    fn stepped_files(
        steps: u64,
        frame: &dyn Fn(u32, &str, u64) -> f64,
        slow: &dyn Fn(u32, &str, u64) -> bool,
    ) -> Vec<(String, String)> {
        let mut files = Vec::new();
        for round in 1..=2 {
            let mut trace =
                "phase,frame,fight,tick,cpu,restart,scene_step,simulation,packet,camera,prepare,record,\
                             springs,cpu_on_core,core,steps\n"
                    .to_owned();
            let mut log = String::new();
            for phase in ["first", "cpu", "gpu"] {
                // A restart frame at tick 1, which the rows leave out, however slow.
                trace.push_str(&format!("{phase},0,0,1,9000.0,7.0,1,1,1,1,1,1,5000.0,9000.0,0,0\n"));
                let mut worst = (0.0, 0);
                let cpu = match phase {
                    "cpu" => 1_500.0,
                    "gpu" => 2_000.0,
                    _ => 3_000.0,
                };
                for tick in (steps..=40).step_by(steps as usize) {
                    let value = frame(round, phase, tick);
                    let times = if slow(round, phase, tick) { 2.0 } else { 1.0 };
                    let core = u32::from(slow(round, phase, tick) && (22..=23).contains(&tick));
                    let main =
                        [10.0, 40.0, 30.0, 3.0, 120.0, 900.0].map(|us| (us * times).to_string()).join(",");
                    trace.push_str(&format!(
                        "{phase},{tick},0,{tick},{},0.0,{main},{value},{},{core},{steps}\n",
                        cpu * times,
                        1_000.0 * times
                    ));
                    if value > worst.0 {
                        worst = (value, tick);
                    }
                }
                log.push_str(
                    &row(phase, "secondary motion", [200.0, 200.0, worst.0], 500)
                        .replace("worst_tick=1", &format!("worst_tick={}", worst.1)),
                );
            }
            files.push((log, trace));
        }
        files
    }

    const SPRINGS: &str = "(run: \"fight\", tier: \"desktop-high\", row: \"secondary motion\", at: Worst, \
                           macbook: 1.0, source: \"a record\", studio: Some(0.5))";

    /// The worst-frame line of `springs`' rounds, and its table row and failure as printed.
    fn tail(rounds: &Rounds) -> (Line, String, Vec<String>) {
        let lines = judge(rounds, &reference(SPRINGS, ""), &unit("fight", ""), None, "desktop-high");
        let line = lines.into_iter().find(|line| line.at == Percentile::Worst).expect("a worst frame's line");
        let (mut out, mut failures, mut unproven) = (String::new(), Vec::new(), Vec::new());
        print(&mut out, &mut failures, &mut unproven, "desktop-high", "`fight`", &line);
        (line, out, failures)
    }

    /// The label needs the frame traces, which the section reads from the batch's folder itself.
    #[test]
    fn the_section_labels_a_one_off_from_the_batchs_traces() {
        let batch = batch("fight", "");
        let dir = std::env::temp_dir().join(format!("sapphire_scale_one_off_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files = stepped_files(
            1,
            &|round, phase, tick| if (round, phase, tick) == (1, "cpu", 20) { 1_300.0 } else { 200.0 },
            &|_, _, _| false,
        );
        let units = batch.every_unit(None);
        for (unit, (log, trace)) in units.iter().zip(files) {
            std::fs::write(dir.join(format!("{}.log", unit.name)), log).unwrap();
            std::fs::write(dir.join(format!("{}.csv", unit.name)), trace).unwrap();
        }
        let status = Status {
            exit: Some(0),
            timed_out: false,
            seconds: 1.0,
            load: None,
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
        let (mut out, mut failures) = (String::new(), Vec::new());
        section(&mut out, &mut failures, &inputs, &reference(SPRINGS, ""), &units, &statuses);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(out.contains("; one-off at tick 20 (r1)"), "{out}");
        assert!(out.contains("**One-off worst frames**"), "{out}");
    }

    /// A worst frame no other reading of its tick repeats is labelled a one-off, its verdict unchanged, with the
    /// worst frame that recurs beside it, under its line, and the main thread's slower window around it (M6 B10d):
    /// round 1's CPU phase read 1.3 ms at tick 20, every other reading of tick 20 0.2 ms, and its main thread ran
    /// twice as slow from tick 18 to 26.
    #[test]
    fn a_worst_frame_read_once_is_a_one_off() {
        let rounds = springs(
            &|round, phase, tick| match (round, phase, tick) {
                (1, "cpu", 20) => 1_300.0,
                (_, _, 30) => 240.0,
                _ => 200.0,
            },
            &|round, phase, tick| round == 1 && phase == "cpu" && (18..=26).contains(&tick),
        );
        let (line, out, failures) = tail(&rounds);
        assert!(
            matches!(line.verdict, Verdict::Over(by) if (by - 1.05).abs() < 1e-9),
            "the verdict stands: {line:?}"
        );
        let one_off = line.one_off.as_ref().expect("a one-off");
        assert_eq!((one_off.tick, one_off.round, one_off.value), (20, 1, 1_300.0));
        assert_eq!(one_off.elsewhere.len(), 5, "r1's `first` and `gpu`, r2's three: {one_off:?}");
        let recurring = one_off.recurring.as_ref().expect("a frame that recurs");
        assert_eq!((recurring.tick, recurring.value, recurring.elsewhere), (30, 240.0, (200.0, 240.0)));
        let disturbance = one_off.disturbance.as_ref().expect("the main thread's phases");
        assert_eq!(disturbance.cpu, (3_000.0, 1_500.0));
        assert_eq!((disturbance.phases, disturbance.on_core), ((2.0, 2.0), Some(2.0)));
        let window = &disturbance.window;
        assert_eq!((window.first_tick, window.last_tick, window.frames, window.slower), (18, 26, 9, 9));
        assert_eq!(window.level_one, 2);
        assert!(
            out.contains(
                "| 1.300 (r1) | **over** by 1.050; one-off at tick 20 (r1); the worst that recurs 0.240 at tick 30 \
                 (r1), under its line |"
            ),
            "{out}"
        );
        assert_eq!(failures.len(), 1, "the over still fails: {failures:?}");
        assert!(failures[0].ends_with("(one-off at tick 20, r1)"), "{failures:?}");
        let detail = one_off.detail(line.translated);
        assert!(detail.starts_with(
            "r1's `cpu` phase read 1.300 ms at tick 20; its other fights, phases and rounds read at most 0.200 (r1 \
             `first`)"
        ));
        assert!(
            detail.contains(
                "Ticks 18 to 26 of its fight read their CPU frame 1.2× their tick's there or more on 9 of 9 frames, \
                 2 on a level-1 core."
            ),
            "{detail}"
        );
        assert!(
            detail.contains("against 1.500 at the same tick in the phase's other fights and rounds"),
            "{detail}"
        );
    }

    /// `rounds` with `lines` added to round `round`'s trace, in its columns (`springs`' header).
    fn traced(mut rounds: Rounds, round: u32, lines: &[&str]) -> Rounds {
        let trace = rounds.rounds[round as usize - 1].trace.as_mut().expect("a trace");
        for line in lines {
            trace.push_str(line);
            trace.push('\n');
        }
        rounds
    }

    /// A trace line of `springs`' columns: phase, tick, restart and secondary motion, the rest as usual.
    fn frame_line(phase: &str, tick: u64, restart: f64, springs: f64) -> String {
        format!("{phase},{tick},0,{tick},1500.0,{restart},10,40,30,3,120,900,{springs},1000.0,0,1")
    }

    /// A tail that recurs a tick or two apart (a texture's upload landing when its read completes) recurs: readings
    /// within two frames' ticks count as the tick's. Three apart, they don't (M6 B10d's review, F1).
    #[test]
    fn a_tail_that_recurs_a_tick_apart_is_not_a_one_off() {
        let apart = |by: u64| {
            springs(
                &move |round, phase, tick| match (round, phase, tick) {
                    (1, "cpu", 20) => 1_300.0,
                    (2, "cpu", t) | (1, "gpu", t) if t == 20 + by => 1_000.0,
                    _ => 200.0,
                },
                &|_, _, _| false,
            )
        };
        assert_eq!(tail(&apart(1)).0.one_off, None, "a tick apart");
        assert_eq!(tail(&apart(2)).0.one_off, None, "two ticks apart");
        let (line, out, _) = tail(&apart(3));
        let one_off = line.one_off.expect("three ticks apart is another tick's work");
        assert_eq!((one_off.tick, one_off.near), (20, 2));
        assert!(out.contains("one-off at tick 20 (r1); the worst that recurs"), "{out}");
    }

    /// On Mobile-Low a frame is two ticks, so readings two frames apart are four ticks apart and still the tick's
    /// own; three frames, six ticks, aren't (M6 B10d's second review, R3).
    #[test]
    fn readings_two_frames_apart_count_at_any_steps_a_frame() {
        let apart = |by: u64| {
            stepped(
                2,
                &move |round, phase, tick| match (round, phase, tick) {
                    (1, "cpu", 20) => 1_300.0,
                    (2, "cpu", t) | (1, "gpu", t) if t == 20 + by => 1_000.0,
                    _ => 200.0,
                },
                &|_, _, _| false,
            )
        };
        assert_eq!(tail(&apart(4)).0.one_off, None, "two frames apart");
        let one_off = tail(&apart(6)).0.one_off.expect("three frames apart");
        assert_eq!((one_off.tick, one_off.near), (20, 4));
    }

    /// With one counted round the phase plays its tick once, so the disturbance's medians are its other warm
    /// phases, never the cold one, and the note says so (M6 B10d's second review, R2).
    #[test]
    fn with_one_round_the_disturbance_reads_the_other_warm_phases() {
        let mut rounds = springs(
            &|round, phase, tick| if (round, phase, tick) == (1, "cpu", 20) { 1_300.0 } else { 200.0 },
            &|round, phase, tick| round == 1 && phase == "cpu" && tick == 20,
        );
        rounds.rounds[1].busy = Some(99.0);
        let (line, _, _) = tail(&rounds);
        let one_off = line.one_off.as_ref().expect("a one-off");
        let disturbance = one_off.disturbance.as_ref().expect("its phases");
        assert_eq!((disturbance.cpu, disturbance.same_phase), ((3_000.0, 2_000.0), false));
        let detail = one_off.detail(line.translated);
        assert!(detail.contains("against 2.000 at the same tick in its other warm phases"), "{detail}");
    }

    /// The rows' own frames only (M6 B10d's review, F3 and F4): a restart frame at the one-off's tick, however slow,
    /// doesn't make it recur; a frame over the round's logged worst (one its row left out) is neither its worst nor
    /// the worst that recurs, with the log's tick or without it; and a trace whose frame at the logged tick isn't
    /// the logged worst is another run's, which labels nothing.
    #[test]
    fn only_the_rows_own_frames_are_read() {
        let base = || {
            springs(
                &|round, phase, tick| match (round, phase, tick) {
                    (1, "cpu", 20) => 1_300.0,
                    (_, _, 30) => 240.0,
                    _ => 200.0,
                },
                &|_, _, _| false,
            )
        };
        let rounds = traced(
            base(),
            1,
            &[
                &frame_line("gpu", 20, 5.0, 5_000.0),
                &frame_line("cpu", 35, 0.0, 2_000.0),
                &frame_line("gpu", 35, 0.0, 2_000.0),
            ],
        );
        let one_off = tail(&rounds).0.one_off.expect("the restart frame at tick 20 is no reading of it");
        assert_eq!((one_off.tick, one_off.value), (20, 1_300.0));
        assert_eq!(
            one_off.recurring.map(|recurring| recurring.tick),
            Some(30),
            "not the 2.0 ms frame over the row"
        );
        // A log with no worst tick: its worst is the most of the round's frames its row read.
        let mut untick = rounds;
        for round in &mut untick.rounds {
            for (_, entry) in &mut round.log.timed {
                if let Entry::Read(timed) = entry {
                    timed.worst_tick = None;
                }
            }
        }
        let one_off = tail(&untick).0.one_off.expect("a one-off");
        assert_eq!((one_off.tick, one_off.value), (20, 1_300.0));
        // The log read 1.5 ms where the trace's frame read 1.3: not this run's trace.
        let mut stale = base();
        for (key, entry) in &mut stale.rounds[0].log.timed {
            if key.0 == "cpu"
                && let Entry::Read(timed) = entry
            {
                timed.worst = 1_500.0;
            }
        }
        let (line, _, _) = tail(&stale);
        assert!(matches!(line.verdict, Verdict::Over(_)), "{line:?}");
        assert_eq!(line.one_off, None);
    }

    /// A disturbed reading of a tail that recurs at its own tick names the tick's recurring reading (F6).
    #[test]
    fn a_disturbed_reading_of_a_tail_names_the_ticks_recurring_reading() {
        let rounds = springs(
            &|round, phase, tick| match (round, phase, tick) {
                (1, "cpu", 20) => 1_300.0,
                (_, _, 20) => 400.0,
                _ => 200.0,
            },
            &|_, _, _| false,
        );
        let (_, out, _) = tail(&rounds);
        assert!(
            out.contains(
                "one-off at tick 20 (r1); the tick's recurring reading 0.400 (r2), **over** its line by 0.150 |"
            ),
            "{out}"
        );
    }

    /// The slower window bridges three frames that aren't slower, never four.
    #[test]
    fn the_slower_window_bridges_a_gap_of_three_frames() {
        let window = |slow: [u64; 2]| {
            let rounds = springs(
                &|round, phase, tick| if (round, phase, tick) == (1, "cpu", 20) { 1_300.0 } else { 200.0 },
                &move |round, phase, tick| round == 1 && phase == "cpu" && slow.contains(&tick),
            );
            let window = tail(&rounds).0.one_off.expect("a one-off").disturbance.expect("its phases").window;
            (window.first_tick, window.last_tick, window.slower)
        };
        assert_eq!(window([20, 24]), (20, 24, 2));
        assert_eq!(window([20, 25]), (20, 20, 1));
    }

    /// A tail every reading of its tick repeats is the engine's: over its line, and no label (M6 B10d).
    #[test]
    fn a_recurring_tail_is_not_a_one_off() {
        let rounds = springs(&|_, _, tick| if tick == 30 { 400.0 } else { 200.0 }, &|_, _, _| false);
        let (line, out, _) = tail(&rounds);
        assert!(matches!(line.verdict, Verdict::Over(_)), "{line:?}");
        assert_eq!(line.one_off, None);
        assert!(out.contains("| 0.400 (r1) | **over** by 0.150 |"), "{out}");
        // Read a little less elsewhere, within a third of it, it still recurs.
        let near = springs(
            &|round, phase, tick| match (round, phase, tick) {
                (2, "cpu", 30) => 400.0,
                (_, _, 30) => 280.0,
                _ => 200.0,
            },
            &|_, _, _| false,
        );
        assert_eq!(tail(&near).0.one_off, None);
    }

    /// A one-off beside a tail that recurs over its line: the label names the tail, over by its own margin (M6
    /// B10d).
    #[test]
    fn a_one_off_beside_a_recurring_tail_over_its_line_says_so() {
        let rounds = springs(
            &|round, phase, tick| match (round, phase, tick) {
                (2, "cpu", 20) => 1_300.0,
                (_, _, 30) => 400.0,
                _ => 200.0,
            },
            &|_, _, _| false,
        );
        let (line, out, _) = tail(&rounds);
        let one_off = line.one_off.as_ref().expect("a one-off");
        assert_eq!((one_off.tick, one_off.round), (20, 2));
        assert!(
            out.contains(
                "one-off at tick 20 (r2); the worst that recurs 0.400 at tick 30 (r1), **over** its line by 0.150 |"
            ),
            "{out}"
        );
        // With no slower main thread, the window is the frame alone.
        let window = &one_off.disturbance.as_ref().expect("its phases").window;
        assert_eq!((window.frames, window.slower), (1, 0));
        // Without a trace, nothing can tell.
        let mut untraced = rounds;
        for round in &mut untraced.rounds {
            round.trace = None;
        }
        assert_eq!(tail(&untraced).0.one_off, None);
    }

    /// A new row with only a proposal is held to 1.5 times it where its run says so, and to nothing elsewhere: 0.25
    /// ms of rain at a factor of 0.4 is 0.15. A row with a proposal that isn't new (M5 B4's columns) stays shown.
    #[test]
    fn a_new_row_holds_within_its_proposal_times_one_and_a_half() {
        let reference = reference(FRAME, "");
        let proposed = |name: &str, p95: f64| {
            row("gpu", name, [100.0, p95, 900.0], 1)
                .replace("budget_us=Some(1) proposed_us=None", "budget_us=None proposed_us=Some(250)")
        };
        let round = |round, p95| {
            let text = proposed("gpu precipitation", p95) + &proposed("gpu taa", 900.0) + &reading(0.04);
            Round { round, log: Log::parse(&text), busy: None, end_load: None, trace: None }
        };
        let rounds = Rounds { rounds: vec![round(1, 140.0), round(2, 160.0)] };
        let rain = unit("fight", "proposals: Some(1.5)");
        let lines = judge(&rounds, &reference, &rain, None, "desktop-high");
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert_eq!((lines[0].line, lines[0].stated.as_deref()), (0.375, Some("1.5× its proposal")));
        assert!(matches!(lines[0].verdict, Verdict::Over(by) if (by - 0.01).abs() < 1e-9), "{lines:?}");
        assert!(judge(&rounds, &reference, &unit("fight", ""), None, "desktop-high").is_empty());
    }

    /// What a storm adds is read in each round alone: 0.3 and 0.4 ms against 1.5 × 0.55 × 0.4 = 0.33.
    #[test]
    fn a_line_on_what_an_arm_adds_reads_each_rounds_difference() {
        let reference = reference(FRAME, "");
        let day = unit(
            "fight",
            "variants: [(name: \"storm\", args: []), (name: \"clear\", args: [])], lines: [(test: 15, row: \
             \"gpu frame\", arm: Some(\"storm\"), less: Some(\"clear\"), ms: {\"desktop-high\": 0.55}, times: 1.5)]",
        );
        let at = |p95: f64| ([p95, p95, p95], 0.04);
        let arms = |storm: [f64; 2]| [fight(&storm.map(at)), fight(&[at(4_000.0), at(4_200.0)])];
        let judged = |storm| judge_differences(&arms(storm), &reference, &day, "desktop-high").remove(0);
        let over = judged([4_300.0, 4_600.0]);
        assert_eq!(over.row, "gpu frame, storm less clear");
        assert_eq!(over.stated.as_deref(), Some("1.5× its rows, exit test 15"));
        assert!(matches!(over.verdict, Verdict::Over(by) if (by - 0.07).abs() < 1e-9), "{over:?}");
        assert_eq!(judged([4_300.0, 4_500.0]).verdict, Verdict::Pass);
        // An arm that never ran the row cost nothing to be read against, and the arm judged must have run it.
        let idle = |arm: usize| {
            let mut arms = arms([200.0, 300.0]);
            for round in &mut arms[arm].rounds {
                for (_, entry) in round.log.timed.iter_mut().filter(|((_, row), _)| row == "gpu frame") {
                    *entry = Entry::NotExercised;
                }
            }
            judge_differences(&arms, &reference, &day, "desktop-high").remove(0).verdict
        };
        assert_eq!(idle(1), Verdict::Pass);
        assert_eq!(idle(0), Verdict::Unproven(0));
        // The storm's own frame has no stated line: its budget alone is read.
        let own = judge(&arms([4_300.0, 4_500.0])[0], &reference, &day, Some("storm"), "desktop-high");
        assert!(own.iter().all(|line| line.stated.is_none()), "{own:?}");
    }

    /// An exit test's line that no measured factor reads fails as not judged (M6 Z3): two rounds at 99 ms against
    /// 11.4 passed in silence where the reference's `studio` was empty or the row had no factor. With the factor
    /// there, the same rounds are over.
    #[test]
    fn a_stated_line_with_no_measured_factor_fails_as_not_judged() {
        let run = unit("fight", "lines: [(test: 2, row: \"gpu frame\", ms: {\"desktop-high\": 11.4})]");
        let rounds = fight(&[([90_000.0, 99_000.0, 99_000.0], 0.04), ([90_000.0, 99_000.0, 99_000.0], 0.04)]);
        let read = |figures: &str| {
            let lines = judge(&rounds, &reference(figures, ""), &run, None, "desktop-high");
            let (mut out, mut failures, mut unproven) = (String::new(), Vec::new(), Vec::new());
            for line in &lines {
                print(&mut out, &mut failures, &mut unproven, "desktop-high", "`fight`", line);
            }
            (lines.into_iter().map(|line| line.verdict).collect::<Vec<_>>(), failures, unproven)
        };
        let (verdicts, failures, unproven) = read(&FRAME.replace(", studio: Some(4.0)", ""));
        assert_eq!(verdicts, [Verdict::NotMeasured]);
        assert!(failures.is_empty(), "{failures:?}");
        assert_eq!(
            unproven,
            ["fight gpu frame on desktop-high: not judged, factor not measured for exit test 2"]
        );
        let (verdicts, _, unproven) = read("");
        assert_eq!(verdicts, [Verdict::NoFactor]);
        assert_eq!(unproven, ["fight gpu frame on desktop-high: not judged, no factor for exit test 2"]);
        let (verdicts, failures, unproven) = read(FRAME);
        assert!(matches!(verdicts[..], [Verdict::Over(_)]), "{verdicts:?}");
        assert_eq!((failures.len(), unproven.len()), (1, 0), "{failures:?}");
    }

    /// A new CPU row is held to its proposal itself (exit test 11, "each within its proposal"), a GPU row to
    /// `proposals` times it.
    #[test]
    fn a_new_cpu_row_holds_within_its_proposal() {
        let text = row("cpu", "water twin", [10.0, 45.0, 90.0], 1)
            .replace("budget_us=Some(1) proposed_us=None", "budget_us=None proposed_us=Some(50)")
            + &reading(0.04);
        let rounds = Rounds {
            rounds: vec![Round { round: 1, log: Log::parse(&text), busy: None, end_load: None, trace: None }],
        };
        let frame = FRAME.replace("gpu frame", "cpu frame");
        let lines = judge(
            &rounds,
            &reference(&frame, ""),
            &unit("fight", "proposals: Some(1.5)"),
            None,
            "desktop-high",
        );
        assert_eq!((lines[0].line, lines[0].stated.as_deref()), (0.05, Some("1× its proposal")), "{lines:?}");
    }

    /// A reference with no Mac Studio figure judges nothing, and the report says so and fails (M6 Z3): it exited 0
    /// before, as a batch that passed does.
    #[test]
    fn a_reference_with_no_studio_figure_is_not_judged_and_fails() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scale/fixtures/reference");
        let manifest =
            ScaleBench::parse(&std::fs::read_to_string(folder.join("scale.ron")).unwrap()).unwrap();
        let unmeasured =
            reference(&FRAME.replace(", studio: Some(4.0)", "").replace("fight", "district-fight"), "");
        let (text, failures) = report(&Inputs {
            manifest: &manifest,
            logs: &folder,
            baseline: None,
            reference: Some(&unmeasured),
            commit: "f4efa213e",
            smoke: false,
        });
        assert!(text.contains("**Not judged:** no line here was read against a measured factor"), "{text}");
        assert!(failures.iter().any(|failure| failure.contains("not judged")), "{failures:#?}");
    }

    /// The MacBook's own logs of the district fight on Desktop-Low at f4efa213e (`district-fight`, both rounds,
    /// its rows cut down to the CPU and GPU phases), judged through hand-made Mac Studio figures: the GPU frame's
    /// at the MacBook's own (a factor of 1, so its verdict is M5's), secondary motion's worst frame at half (so its
    /// 1.57 ms at v0.2.0 fails against 0.25), and the CPU frame's not measured.
    #[test]
    fn the_macbooks_own_logs_judge_through_hand_made_studio_figures() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scale/fixtures/reference");
        let manifest =
            ScaleBench::parse(&std::fs::read_to_string(folder.join("scale.ron")).unwrap()).unwrap();
        let reference =
            Reference::parse(&std::fs::read_to_string(folder.join("reference.ron")).unwrap()).unwrap();
        let inputs = Inputs {
            manifest: &manifest,
            logs: &folder,
            baseline: None,
            reference: Some(&reference),
            commit: "f4efa213e",
            smoke: false,
        };
        let (text, failures) = report(&inputs);
        let lines: Vec<&str> =
            text.lines().filter(|line| line.starts_with("| Desktop-Low | `district-fight`")).collect();
        let line = |row: &str, at: &str| {
            lines
                .iter()
                .find(|line| line.contains(&format!("| {row} | {at} |")))
                .unwrap_or_else(|| panic!("{row} {at} in {lines:#?}"))
        };
        // The frame: r1, the valid round (r2's lock is 0.631), 8.088 ms against 14.
        assert!(
            line("gpu frame", "p95")
                .ends_with("| 14.00 | 1.000, its own at f4efa213e | 14.00 | 8.088 (r1) | pass |")
        );
        // A pass row takes the frame's factor and is read on its frames with no upload in flight.
        assert!(line("gpu main", "p95").contains(
            "1.000, the `gpu frame`'s at f4efa213e | 4.900 | 4.345 (r1, no upload in flight) | pass"
        ));
        // On Metal the prepasses and shadows are one depth-only row.
        assert!(line("gpu depth only", "p95").contains("| pass |"));
        assert!(!lines.iter().any(|line| line.contains("| gpu prepasses |")));
        // The tail: 1.570 ms worst (r1, whose p95 is the lesser) over 0.250.
        assert!(
            line("secondary motion", "worst")
                .contains("| 0.500 | 0.500, its own at f4efa213e | 0.250 | 1.570 (r1) | **over** by 1.320 |")
        );
        assert!(line("cpu frame", "p95").contains("| factor not measured |"));
        assert!(line("secondary motion", "p95").contains("not measured, the `cpu frame`'s"));
        // The cut-down logs omit the restart and their reference has no restart factor. Diagnostic
        // output still shows the measured rows, but can't satisfy today's timed replay requirement.
        assert!(line("restart", "worst").contains("| none | no factor:"));
        assert_eq!(
            failures,
            [
                "historical logs without a preparation identity are diagnostic only",
                "district-fight secondary motion on desktop-low: worst 1.570 ms over its translated line 0.250 ms by 1.320",
                "district-fight restart on desktop-low: not judged, no factor for exit test 4",
            ]
        );
        let tally = text.lines().find(|line| line.starts_with("**Tally:**")).expect("the tally");
        assert!(tally.contains("1 over)") && tally.contains("factor not measured"), "{tally}");
        // Without a reference, no such section.
        let (without, _) = report(&Inputs { reference: None, ..inputs });
        assert!(!without.contains("## Judged on the Mac Studio"));
    }

    #[test]
    fn two_burst_timings_use_the_district_fights_cpu_frame() {
        let batch = ScaleBench::parse(include_str!("../../../../../bench/scale.ron")).unwrap();
        let reference = Reference::parse(include_str!("../../../../../bench/reference.ron")).unwrap();
        let run = batch.run("district-bursts").unwrap();
        for (tier, ms, ratio) in [
            ("desktop-high", 0.3, 2.8022 / 2.9827),
            ("desktop-low", 0.2, 2.0659 / 2.1563),
            ("mobile-high", 0.2, 1.2891 / 1.3045),
            ("mobile-low", 0.4, 1.4694 / 1.4912),
        ] {
            let us = 1000.0 * ms * ratio;
            let measured = |us| row("cpu", "physical animation", [us; 3], 0);
            let low = measured(us - 1.0);
            let high = measured(us + 1.0);
            let line = |logs: &[&str]| {
                let rounds = super::super::tests::rounds(logs);
                judge(&rounds, &reference, run, None, tier)
                    .into_iter()
                    .find(|l| l.row == "physical animation")
                    .unwrap()
            };
            let pass = line(&[&low, &low]);
            assert_eq!(pass.verdict, Verdict::Pass);
            assert!(pass.factor.contains("borrowed from `district-fight` (the `cpu frame`'s)"), "{pass:?}");
            assert_eq!(line(&[&low]).verdict, Verdict::Unproven(1));
            assert_eq!(line(&[&low, &measured(f64::NAN)]).verdict, Verdict::Unproven(1));
            assert!(matches!(line(&[&low, &high]).verdict, Verdict::Over(_)));
            assert!(matches!(line(&[&high, &low]).verdict, Verdict::Over(_)));
        }
    }

    #[test]
    fn nature_cpu_limits_require_both_rounds_with_their_own_or_borrowed_factor() {
        let batch = ScaleBench::parse(include_str!("../../../../../bench/scale.ron")).unwrap();
        for (tier, cull) in
            [("desktop-high", 150), ("desktop-low", 200), ("mobile-high", 250), ("mobile-low", 400)]
        {
            for (run, name, limit) in
                [("nature-forest", "field cull", cull), ("nature-coast", "water twin", 50)]
            {
                for borrowed in [true, false] {
                    let source = if borrowed { "fight" } else { run };
                    let anchor = FRAME
                        .replace("fight", source)
                        .replace("desktop-high", tier)
                        .replace("gpu frame", "cpu frame")
                        .replace("Some(4.0)", "Some(10.0)");
                    let loan = format!("(run: \"{run}\", from: \"fight\", why: \"test\")");
                    let reference = reference(&anchor, if borrowed { &loan } else { "" });
                    let verdict = |samples: [i32; 2]| {
                        let logs = samples.map(|us| {
                            if us == 0 { String::new() } else { row("cpu", name, [f64::from(us); 3], 1) }
                        });
                        let rounds = super::super::tests::rounds(&[&logs[0], &logs[1]]);
                        judge(&rounds, &reference, batch.run(run).unwrap(), borrowed.then_some("walk"), tier)
                            .into_iter()
                            .find(|l| l.row == name)
                            .unwrap()
                            .verdict
                    };
                    assert_eq!(verdict([0, 0]), Verdict::Unproven(0));
                    assert_eq!(verdict([0, limit]), Verdict::Unproven(1));
                    assert_eq!(verdict([limit - 1, limit]), Verdict::Pass);
                    assert!(matches!(verdict([limit + 1, limit]), Verdict::Over(_)));
                    assert!(matches!(verdict([limit, limit + 1]), Verdict::Over(_)));
                }
            }
        }
    }
}
