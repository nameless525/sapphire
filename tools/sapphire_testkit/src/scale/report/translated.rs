//! The lines as judged on the Mac Studio (M6 B10): with `--reference`, every budgeted row of every unit, judged
//! at its line through the reference's factor (`scale::reference`; docs/m6-plan.md §1, "Judged on the Mac
//! Studio"). The bench logs each row's budget as the spec writes it, which is the line as written; the factor is
//! the Mac Studio's reading of the row at an anchor over the MacBook's, so the translated line keeps the distance
//! the MacBook's line set.
//!
//! - **The figure** is the one the verdicts read: the round with the least p95, valid rounds only on the GPU, a
//!   pass row on its frames with no upload in flight where the backend overlaps its passes, and the prepasses and
//!   shadows as one depth-only row there. Every row is read at p95; one the reference holds a worst frame for is
//!   read at its worst frame too (exit test 4's tails), from the same round.
//! - **A factor not measured** (the Mac Studio's side of its figure empty) judges nothing, and nor does a row with
//!   no factor at all; both say so.
//! - **The floor:** where the figure passes its translated line by less than the row's spread between the rounds
//!   the verdict reads from (at least two), another round could have read it over: "below this Mac's floor",
//!   which fails nothing and passes nothing.
//! - **An over** is always an over, whatever the spread: the figure is the least valid round's, so every valid round
//!   is over too. It fails the report, as a verdict's fail does.
//! - **The tally** closes the section: how many rows were judged, over, below the floor, not measured and without a
//!   factor, so a report that judged nothing says so (it still exits 0 unless a row is over).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::verdict::{DEPTH_ONLY, DEPTH_ROWS};
use super::{Inputs, QuietCell, Rounds, TimedCell, gather, ms, title};
use crate::scale::log::Entry;
use crate::scale::manifest::Unit;
use crate::scale::reference::{Factor, How, Key, Percentile, Reference};
use crate::scale::status::Status;

/// One budgeted row of a unit, at one percentile, judged.
#[derive(Debug, PartialEq)]
struct Line {
    row: String,
    at: Percentile,
    /// The line as written, the bench's budget, in ms.
    line: f64,
    /// The factor's text, as the table prints it.
    factor: String,
    /// The translated line, in ms, where the factor is measured.
    translated: Option<f64>,
    /// The figure, in ms, the round it's from, and whether it's the frames with no upload in flight.
    figure: f64,
    round: u32,
    quiet: bool,
    verdict: Verdict,
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Pass,
    /// Over its translated line by this many ms.
    Over(f64),
    /// Nearer its translated line than the rounds' spread, in ms.
    BelowFloor(f64),
    NotMeasured,
    NoFactor,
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
            Self::NotMeasured => "factor not measured".to_owned(),
            Self::NoFactor => "no factor: the MacBook read nothing this row can take".to_owned(),
        }
    }
}

/// The section: a table of every unit's budgeted rows on each tier, and a failure for each over.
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
        "Each budgeted row's line as written (the bench's budget) times its factor, the Mac Studio's reading of \
         the row at an anchor over the MacBook's (docs/m6-plan.md §1, \"Judged on the Mac Studio\"), against the \
         figure the verdicts read: p95, and the worst frame where the reference holds one. A factor is the row's \
         own, else its class's, else its frame row's, else borrowed from the unit named; anchors, preferred \
         first: {}. A factor not measured judges nothing. Where the figure passes its translated line by less than \
         its rounds' spread, it is below this Mac's floor and judges nothing; an over is always an over. Times in \
         ms.\n",
        anchors.join("; ")
    );
    let _ = writeln!(out, "| Tier | Unit | Row | At | Line | Factor | Translated | Figure | Verdict |");
    let _ = writeln!(out, "|---|---|---|---|---|---|---|---|---|");
    let mut tally = Tally::default();
    for (tier_index, tier) in manifest.tiers.iter().enumerate() {
        for (run_index, run) in manifest.runs.iter().enumerate() {
            if !run.on(&tier.name) || !run.devices.is_empty() {
                continue;
            }
            let arms: Vec<Option<usize>> = if run.variants.is_empty() {
                vec![None]
            } else {
                (0..run.variants.len()).map(Some).collect()
            };
            for variant in arms {
                let rounds = gather(inputs, units, statuses, run_index, tier_index, variant, None);
                let arm = variant.map(|variant| run.variants[variant].name.as_str());
                let unit =
                    arm.map_or_else(|| format!("`{}`", run.name), |arm| format!("`{}` {arm}", run.name));
                for line in judge(&rounds, reference, &run.name, arm, &tier.name) {
                    tally.count(&line.verdict);
                    let figure = format!(
                        "{} (r{}{})",
                        ms(line.figure * 1000.0),
                        line.round,
                        if line.quiet { ", no upload in flight" } else { "" }
                    );
                    let translated = line.translated.map_or_else(|| "—".to_owned(), |t| ms(t * 1000.0));
                    let _ = writeln!(
                        out,
                        "| {} | {unit} | {} | {} | {} | {} | {translated} | {figure} | {} |",
                        title(&tier.name),
                        line.row,
                        line.at.name(),
                        ms(line.line * 1000.0),
                        line.factor,
                        line.verdict.text()
                    );
                    if let Verdict::Over(by) = line.verdict {
                        failures.push(format!(
                            "{} {} on {}: {} {} ms over its translated line {translated} ms by {}",
                            unit.replace('`', ""),
                            line.row,
                            tier.name,
                            line.at.name(),
                            ms(line.figure * 1000.0),
                            ms(by * 1000.0)
                        ));
                    }
                }
            }
        }
    }
    let _ = writeln!(
        out,
        "\n**Tally:** {} judged ({} pass, {} over), {} below this Mac's floor, {} factor not measured, {} no factor.",
        tally.pass + tally.over,
        tally.pass,
        tally.over,
        tally.below_floor,
        tally.not_measured,
        tally.no_factor
    );
    let _ = writeln!(out);
}

/// The section's closing count of its rows by verdict.
#[derive(Debug, Default, PartialEq)]
struct Tally {
    pass: usize,
    over: usize,
    below_floor: usize,
    not_measured: usize,
    no_factor: usize,
}

impl Tally {
    fn count(&mut self, verdict: &Verdict) {
        let count = match verdict {
            Verdict::Pass => &mut self.pass,
            Verdict::Over(_) => &mut self.over,
            Verdict::BelowFloor(_) => &mut self.below_floor,
            Verdict::NotMeasured => &mut self.not_measured,
            Verdict::NoFactor => &mut self.no_factor,
        };
        *count += 1;
    }
}

/// Every budgeted row of a unit's rounds, judged: in the `cpu` and `gpu` phases, as the verdicts take them.
fn judge(rounds: &Rounds, reference: &Reference, run: &str, arm: Option<&str>, tier: &str) -> Vec<Line> {
    let overlaps = rounds.overlaps();
    let mut keys: Vec<(String, String)> = Vec::new();
    for round in &rounds.rounds {
        for ((phase, row), entry) in &round.log.timed {
            let budgeted = matches!(entry, Entry::Read(timed) if timed.budget.is_some());
            let judged = phase == "cpu" || phase == "gpu";
            let depth = phase == "gpu"
                && (overlaps && DEPTH_ROWS.contains(&row.as_str()) || !overlaps && row == DEPTH_ONLY);
            if budgeted && judged && !depth && !keys.iter().any(|(p, r)| p == phase && r == row) {
                keys.push((phase.clone(), row.clone()));
            }
        }
    }
    let mut lines = Vec::new();
    for (phase, row) in keys {
        let key = |at| Key { run, arm, tier, row: &row, at };
        let worst = reference.factor(key(Percentile::Worst)).is_some_and(|factor| factor.how == How::Own);
        for at in [Percentile::P95, Percentile::Worst] {
            if at == Percentile::Worst && !worst {
                continue;
            }
            let quiet = overlaps && phase == "gpu" && row != "gpu frame";
            let Some((figure, round, budget, spread)) = reading(rounds, &phase, &row, at, quiet) else {
                continue;
            };
            let factor = reference.factor(key(at));
            let translated = factor.as_ref().and_then(Factor::value).map(|value| budget * value);
            let verdict = match (&factor, translated) {
                (None, _) => Verdict::NoFactor,
                (Some(_), None) => Verdict::NotMeasured,
                (Some(_), Some(translated)) => match spread {
                    // The figure is the least valid round's: over its line, every valid round is over.
                    Some(spread) if figure <= translated && translated - figure <= spread => {
                        Verdict::BelowFloor(spread)
                    }
                    _ if figure > translated => Verdict::Over(figure - translated),
                    _ => Verdict::Pass,
                },
            };
            lines.push(Line {
                row: row.clone(),
                at,
                line: budget,
                factor: factor.as_ref().map_or_else(|| "none".to_owned(), factor_text),
                translated,
                figure,
                round,
                quiet,
                verdict,
            });
        }
    }
    lines
}

/// The row's figure at `at` in ms, from the round the verdicts read, its round, its budget in ms, and its
/// spread over the rounds read (each round's figure at `at`; only with two or more). `None` where no round can
/// be read: a row every round voids, or a pass row with too few frames free of uploads, as the verdicts leave
/// them unjudged.
fn reading(
    rounds: &Rounds,
    phase: &str,
    row: &str,
    at: Percentile,
    quiet: bool,
) -> Option<(f64, u32, f64, Option<f64>)> {
    let budget = rounds.rounds.iter().find_map(|round| match round.log.timed(phase, row) {
        Some(Entry::Read(timed)) => timed.budget,
        _ => None,
    })? / 1000.0;
    let valid = |round: &&super::Round| phase != "gpu" || !round.void();
    let (figure, round, each): (f64, u32, Vec<f64>) = if quiet {
        // The no-upload reading has no worst frame.
        if at != Percentile::P95 {
            return None;
        }
        let QuietCell::Round(round, quiet, _) = rounds.quiet(phase, row) else { return None };
        let each =
            rounds.rounds.iter().filter(valid).filter_map(|r| r.log.no_upload(phase, row)).map(|q| q.p95);
        (quiet.p95, round, each.collect())
    } else {
        let TimedCell::Round(round, timed) = rounds.judged(phase, row) else { return None };
        let pick = |timed: &crate::scale::log::Timed| match at {
            Percentile::P50 => timed.p50,
            Percentile::P95 => timed.p95,
            Percentile::Worst => timed.worst,
        };
        let each = rounds.rounds.iter().filter(valid).filter_map(|r| match r.log.timed(phase, row) {
            Some(Entry::Read(timed)) => Some(pick(&timed)),
            _ => None,
        });
        (pick(&timed), round, each.collect())
    };
    let spread = (each.len() >= 2).then(|| {
        let (least, most) =
            each.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, m), &v| (l.min(v), m.max(v)));
        (most - least) / 1000.0
    });
    Some((figure / 1000.0, round, budget, spread))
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
                    Round { round, log: Log::parse(&text), load: None, trace: None }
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

    const FRAME: &str = "(run: \"fight\", tier: \"desktop-high\", row: \"gpu frame\", at: P95, macbook: 10.0, \
                         source: \"a record\", studio: Some(4.0))";

    /// The arithmetic: 12 ms × 4 / 10 is a translated line of 4.8 ms, which 5.0 is over by 0.2 and 4.5 passes.
    #[test]
    fn a_row_is_judged_at_its_line_times_its_factor() {
        let reference = reference(FRAME, "");
        let over =
            judge(&fight(&[([4_000.0, 5_000.0, 6_000.0], 0.05)]), &reference, "fight", None, "desktop-high");
        assert_eq!(over.len(), 1);
        let line = &over[0];
        assert_eq!((line.line, line.round, line.at), (12.0, 1, Percentile::P95));
        assert!((line.translated.unwrap() - 4.8).abs() < 1e-9);
        assert!(matches!(line.verdict, Verdict::Over(by) if (by - 0.2).abs() < 1e-9), "{line:?}");
        assert_eq!(line.factor, "0.400, its own at a");
        let pass =
            judge(&fight(&[([4_000.0, 4_500.0, 6_000.0], 0.05)]), &reference, "fight", None, "desktop-high");
        assert_eq!(pass[0].verdict, Verdict::Pass);
    }

    /// A factor whose Mac Studio side is empty, and a row with none at all, judge nothing and say why.
    #[test]
    fn a_missing_factor_judges_nothing() {
        let rounds = fight(&[([4_000.0, 5_000.0, 6_000.0], 0.05)]);
        let unmeasured = reference(&FRAME.replace(", studio: Some(4.0)", ""), "");
        let line = &judge(&rounds, &unmeasured, "fight", None, "desktop-high")[0];
        assert_eq!((line.verdict.text(), line.translated), ("factor not measured".to_owned(), None));
        assert_eq!(line.factor, "not measured, its own (MacBook 10.000 at a)");
        let line = &judge(&rounds, &unmeasured, "walk", None, "desktop-high")[0];
        assert_eq!(line.verdict, Verdict::NoFactor);
    }

    /// A unit the MacBook never ran is judged through the unit it borrows from, and its factor says so.
    #[test]
    fn a_borrowed_factor_is_marked() {
        let reference =
            reference(FRAME, "(run: \"heavy\", from: \"fight\", why: \"the fight with more effects\")");
        let line =
            &judge(&fight(&[([4_000.0, 4_500.0, 6_000.0], 0.05)]), &reference, "heavy", None, "desktop-high")
                [0];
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
        let line = &judge(&rounds, &reference, "fight", None, "desktop-high")[0];
        assert!(
            matches!(line.verdict, Verdict::BelowFloor(spread) if (spread - 0.2).abs() < 1e-9),
            "{line:?}"
        );
        assert!(line.verdict.text().starts_with("below this Mac's floor"));
        // Far from the line, the spread doesn't matter.
        let rounds = fight(&[([4_000.0, 5_100.0, 6_000.0], 0.05), ([4_000.0, 5_200.0, 6_000.0], 0.04)]);
        assert!(matches!(
            judge(&rounds, &reference, "fight", None, "desktop-high")[0].verdict,
            Verdict::Over(_)
        ));
    }

    /// An over is an over whatever the spread: rounds of 4.9 and 5.2 against a translated 4.8 are both over, and the
    /// figure, the lesser, says so; the floor reads only a figure under its line.
    #[test]
    fn a_figure_over_its_line_is_over_whatever_the_spread() {
        let reference = reference(FRAME, "");
        let rounds = fight(&[([4_000.0, 4_900.0, 6_000.0], 0.05), ([4_000.0, 5_200.0, 6_000.0], 0.04)]);
        let line = &judge(&rounds, &reference, "fight", None, "desktop-high")[0];
        assert!(matches!(line.verdict, Verdict::Over(by) if (by - 0.1).abs() < 1e-9), "{line:?}");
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
        assert_eq!(failures.len(), 1, "{failures:#?}");
        let tally = text.lines().find(|line| line.starts_with("**Tally:**")).expect("the tally");
        assert!(tally.contains("1 over)") && tally.contains("factor not measured"), "{tally}");
        assert!(
            failures[0].starts_with("district-fight secondary motion on desktop-low: worst 1.570 ms over")
        );
        // Without a reference, no such section.
        let (without, _) = report(&Inputs { reference: None, ..inputs });
        assert!(!without.contains("## Judged on the Mac Studio"));
    }
}
