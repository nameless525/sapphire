//! The Mac Studio's side of the reference (M6 B0): each figure's `studio`, read from a folder of the anchor's
//! rounds, so the next re-measure fills it by running this again (`sapphire_testkit scale studio`).
//!
//! A figure is the median of the folder's valid rounds of its unit, tier, row and percentile, by the reference's
//! rule (`bench/reference.ron`'s header; spec §3.11): a round counts on every row, the CPU's too, unless the
//! display's lock or a busy machine voids it (`Round::void`), as the report reads the same folder. A row
//! is read from its phase's `fight row`, the GPU's for a `gpu …` row and the CPU's otherwise; `restart` is the
//! restart row (M6 B3), the CPU phase's restart's own time, read from its `fight excluded` line, or in a log from
//! before B3 from its `fight phase` line. A figure whose unit isn't in the manifest, or whose unit the folder
//! holds no round of, keeps its line as it was, and the table says why. A figure whose row at least one of the
//! unit's rounds in the folder read, every round that read it void, loses any `studio` it had: an old reading
//! from rounds since moved aside is no figure these rounds give, and the table says it was dropped. One whose
//! row no round read keeps its line. Rounds past the manifest's count that the folder holds
//! (a unit taken again as `r3`, `r4` …, B0's extra rounds of a unit still locked) count as the manifest's do.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use super::{Inputs, Round, gather};
use crate::scale::log::Entry;
use crate::scale::manifest::Unit;
use crate::scale::reference::{Figure, Percentile, Reference};
use crate::scale::status::Status;

/// The restart row's name in the reference (M6 B3's row, B0's divisor for exit test 4's restart line).
pub const RESTART: &str = "restart";

/// The reference with the anchor's `studio` figures written in, and a table of what each figure read.
#[derive(Debug)]
pub struct Filled {
    pub text: String,
    pub table: String,
    /// How many of the anchor's figures got a `studio` figure.
    pub filled: usize,
    /// How many the manifest holds and the folder gave none.
    pub unread: usize,
    /// How many of those had a `studio` figure taken away: rounds read the row, every one of them void.
    pub dropped: usize,
}

/// What one figure read from the folder.
enum Read {
    /// The median, in ms, and the valid rounds and void ones by number.
    Figure(f64, Vec<u32>, Vec<u32>),
    /// No valid round read the row: the void rounds by number, and whether any of them read it (the figure's
    /// old `studio` is then dropped).
    Nothing(Vec<u32>, bool),
    /// The manifest has no such run, arm or tier: another manifest's.
    NotHere,
}

/// Fills the `studio` side of `inputs.commit`'s anchor in `text`, the reference `reference` was parsed from,
/// from `inputs.logs`, named as `inputs.manifest`'s units. `Err` where the anchor is missing or the text's figure
/// lines don't follow the document's, one a line.
pub fn fill(inputs: &Inputs<'_>, reference: &Reference, text: &str) -> Result<Filled, String> {
    let commit = inputs.commit;
    let anchor = reference
        .anchors
        .iter()
        .find(|anchor| anchor.commit == commit)
        .ok_or_else(|| format!("the reference has no anchor {commit:?}"))?;
    let manifest = inputs.manifest;
    let units = with_extra_rounds(manifest.every_unit(None), inputs.logs);
    let statuses: BTreeMap<&str, Option<Status>> =
        units.iter().map(|unit| (unit.name.as_str(), Status::read(inputs.logs, &unit.name))).collect();
    let reads: Vec<Read> = anchor
        .figures
        .iter()
        .map(|figure| {
            let Some(run) = manifest.runs.iter().position(|run| run.name == figure.run) else {
                return Read::NotHere;
            };
            let Some(tier) = manifest.tiers.iter().position(|tier| tier.name == figure.tier) else {
                return Read::NotHere;
            };
            let variants = &manifest.runs[run].variants;
            let variant = match &figure.arm {
                None if variants.is_empty() => None,
                Some(arm) => match variants.iter().position(|variant| &variant.name == arm) {
                    Some(at) => Some(at),
                    None => return Read::NotHere,
                },
                None => return Read::NotHere,
            };
            if !manifest.runs[run].on(&figure.tier) {
                return Read::NotHere;
            }
            let rounds = gather(inputs, &units, &statuses, run, tier, variant, None).rounds;
            read(figure, &rounds)
        })
        .collect();

    let mut out = String::new();
    let mut figures = anchor.figures.iter().zip(&reads);
    // Whether the line is among the anchor's figures: from its `commit` to the close of its `figures` list.
    let (mut current, mut listing) = (false, false);
    for line in text.split_inclusive('\n') {
        if let Some(named) = line.split("commit: \"").nth(1).and_then(|rest| rest.split('"').next()) {
            current = named == commit;
        }
        if line.contains("figures: [") {
            listing = current;
        } else if line.trim_start().starts_with(']') {
            listing = false;
        }
        if !listing || !line.trim_start().starts_with("(run: \"") {
            out.push_str(line);
            continue;
        }
        let (figure, read) =
            figures.next().ok_or_else(|| format!("{commit}: more figure lines than the anchor's figures"))?;
        let says = |field: &str, value: &str| line.contains(&format!("{field}: \"{value}\""));
        if !says("run", &figure.run) || !says("tier", &figure.tier) || !says("row", &figure.row) {
            return Err(format!("{commit}: the line {:?} isn't the figure {}", line.trim(), name(figure)));
        }
        match read {
            Read::Figure(value, ..) => out.push_str(&with_studio(line, *value)),
            Read::Nothing(_, true) => out.push_str(&without_studio(line)),
            Read::Nothing(_, false) | Read::NotHere => out.push_str(line),
        }
    }
    if figures.next().is_some() {
        return Err(format!("{commit}: the anchor's figures aren't each on a line of their own"));
    }

    let mut table = String::new();
    let _ = writeln!(table, "## The Mac Studio's figures at {commit}\n");
    let _ = writeln!(
        table,
        "| Unit | Tier | Row | At | MacBook | Mac Studio | Factor | Valid rounds | Void rounds |"
    );
    let _ = writeln!(table, "|---|---|---|---|---|---|---|---|---|");
    let (mut filled, mut unread, mut dropped) = (0, 0, 0);
    for (figure, read) in anchor.figures.iter().zip(&reads) {
        let unit =
            figure.arm.as_ref().map_or_else(|| figure.run.clone(), |arm| format!("{} {arm}", figure.run));
        let rounds = |list: &[u32]| {
            if list.is_empty() {
                "none".to_owned()
            } else {
                list.iter().map(|round| format!("r{round}")).collect::<Vec<_>>().join(", ")
            }
        };
        let (studio, factor, valid, void) = match read {
            Read::Figure(value, valid, void) => {
                filled += 1;
                (trim(*value), format!("{:.3}", value / figure.macbook), rounds(valid), rounds(void))
            }
            Read::Nothing(void, voided) => {
                unread += 1;
                let studio = if figure.studio.is_some() && *voided {
                    dropped += 1;
                    format!("no valid round; its old {} dropped", trim(figure.studio.unwrap_or_default()))
                } else {
                    "no valid round".to_owned()
                };
                (studio, "—".to_owned(), "none".to_owned(), rounds(void))
            }
            Read::NotHere => continue,
        };
        let _ = writeln!(
            table,
            "| `{unit}` | {} | {} | {} | {} | {studio} | {factor} | {valid} | {void} |",
            figure.tier,
            figure.row,
            figure.at.name(),
            trim(figure.macbook),
        );
    }
    let left = reads.iter().filter(|read| matches!(read, Read::NotHere)).count();
    let _ = writeln!(
        table,
        "\n{filled} figures read, {unread} with no valid round here ({dropped} of them an old figure dropped), {left} \
         another manifest's (left as they were)."
    );
    Ok(Filled { text: out, table, filled, unread, dropped })
}

/// `units` and, for each first-round unit, every later round the folder holds a log of that `units` doesn't
/// name, numbered as its file is: extra rounds taken past the manifest's count read as its own rounds do.
fn with_extra_rounds(mut units: Vec<Unit>, logs: &Path) -> Vec<Unit> {
    let Ok(entries) = std::fs::read_dir(logs) else { return units };
    let named: BTreeSet<String> = units.iter().map(|unit| unit.name.clone()).collect();
    let mut extra = Vec::new();
    for entry in entries.flatten() {
        let file = entry.file_name();
        let Some(stem) = file.to_str().and_then(|file| file.strip_suffix(".log")) else { continue };
        let Some((base, number)) = stem.rsplit_once(".r") else { continue };
        let Ok(round) = number.parse::<u32>() else { continue };
        if named.contains(stem) {
            continue;
        }
        let first = format!("{base}.r1");
        if let Some(unit) = units.iter().find(|unit| unit.name == first) {
            extra.push(Unit { name: stem.to_owned(), round, ..unit.clone() });
        }
    }
    extra.sort_by(|a, b| a.name.cmp(&b.name));
    units.extend(extra);
    units
}

/// The figure's median over the valid rounds that read its row.
fn read(figure: &Figure, rounds: &[Round]) -> Read {
    let mut values = Vec::new();
    let (mut valid, mut void, mut voided) = (Vec::new(), Vec::new(), false);
    for round in rounds {
        let reading = statistic(round, &figure.row, figure.at);
        if round.void() {
            void.push(round.round);
            voided |= reading.is_some();
            continue;
        }
        if let Some(micros) = reading {
            values.push(micros / 1000.0);
            valid.push(round.round);
        }
    }
    if values.is_empty() {
        return Read::Nothing(void, voided);
    }
    Read::Figure(super::median(values), valid, void)
}

/// A round's reading of `row` at `at`, in µs.
fn statistic(round: &Round, row: &str, at: Percentile) -> Option<f64> {
    if row == RESTART {
        return round.restart();
    }
    let phase = if row.starts_with("gpu ") { "gpu" } else { "cpu" };
    let Some(Entry::Read(timed)) = round.log.timed(phase, row) else { return None };
    Some(match at {
        Percentile::P50 => timed.p50,
        Percentile::P95 => timed.p95,
        Percentile::Worst => timed.worst,
    })
}

/// The figure's line with `studio` set to `value`, in place of any it had.
fn with_studio(line: &str, value: f64) -> String {
    let mut body = line.trim_end().to_owned();
    let ending = &line[body.len()..];
    if let Some(at) = body.find(", studio: Some(")
        && let Some(close) = body[at..].find(')')
    {
        body.replace_range(at..at + close + 1, "");
    }
    let closing = body.rfind(')').unwrap_or(body.len());
    body.insert_str(closing, &format!(", studio: Some({})", trim(value)));
    body + ending
}

/// The figure's line with no `studio`.
fn without_studio(line: &str) -> String {
    match line.find(", studio: Some(") {
        Some(at) => match line[at..].find(')') {
            Some(close) => format!("{}{}", &line[..at], &line[at + close + 1..]),
            None => line.to_owned(),
        },
        None => line.to_owned(),
    }
}

/// A figure to four places, as the MacBook's are written, without trailing zeros.
fn trim(value: f64) -> String {
    let text = format!("{value:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn name(figure: &Figure) -> String {
    let arm = figure.arm.as_deref().map(|arm| format!(" {arm}")).unwrap_or_default();
    format!("{}{arm} {} {} {}", figure.run, figure.tier, figure.row, figure.at.name())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::scale::manifest::ScaleBench;

    fn manifest() -> ScaleBench {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scale/fixtures/reference/scale.ron");
        // Four rounds, so two can be void.
        ScaleBench::parse(&std::fs::read_to_string(path).unwrap().replace("rounds: 2,", "rounds: 4,"))
            .unwrap()
    }

    /// A fight round's log: its CPU frame, GPU frame and secondary-motion rows, the display's lock and the
    /// restart, in the v0.2.0 form (`fight phase`) or B3's (`fight excluded`).
    fn round(cpu_p95: f64, gpu: [f64; 3], lock: f64, restart: f64, excluded: bool) -> String {
        let row = |phase: &str, row: &str, [p50, p95, worst]: [f64; 3]| {
            format!(
                "x  INFO sapphire::sandbox: fight row phase=\"{phase}\" row=\"{row}\" p50_us=\"{p50}\" \
                 p95_us=\"{p95}\" p99_us=\"{p95}\" worst_us=\"{worst}\" budget_us=None\n"
            )
        };
        let restart = if excluded {
            format!(
                "x  INFO sapphire::sandbox: fight excluded phase=\"cpu\" reason=\"restart\" frames=3 \
                 restart_us_p50=\"4.0\" restart_us_worst=\"{restart}\"\n"
            )
        } else {
            format!("x  INFO sapphire::sandbox: fight phase phase=\"cpu\" frames=1600 restart_us={restart}\n")
        };
        [
            row("cpu", "cpu frame", [cpu_p95 / 2.0, cpu_p95, cpu_p95 * 2.0]),
            row("cpu", "secondary motion", [100.0, 200.0, 1500.0]),
            row("gpu", "gpu frame", gpu),
            format!(
                "x  INFO sapphire::sandbox: fight gpu reading phase=\"gpu\" backend=\"metal\" overlaps=true \
                 timed_frames=1599 no_upload_frames=600 slow_frames=120 lock={lock}\n"
            ),
            restart,
        ]
        .concat()
    }

    /// A scratch folder holding the reference fixture's `district-fight` rounds on Desktop-Low.
    fn folder(name: &str, rounds: &[(u32, String, f64)]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sapphire-studio-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (number, log, load) in rounds {
            let unit = format!("district-fight.desktop-low.r{number}");
            std::fs::write(dir.join(format!("{unit}.log")), log).unwrap();
            std::fs::write(
                dir.join(format!("{unit}.status")),
                format!("exit=0\ntimed_out=false\nseconds=30.0\nload={load}\n"),
            )
            .unwrap();
        }
        dir
    }

    fn reference() -> String {
        let figure = |tier: &str, row: &str, at: &str, macbook: f64, studio: &str| {
            format!(
                "                (run: \"district-fight\", tier: \"{tier}\", row: \"{row}\", at: {at}, macbook: \
                 {macbook}, source: \"a record\"{studio}),\n"
            )
        };
        [
            "(\n    type: \"sapphire::testkit::Reference\",\n    version: 1,\n    data: (\n        anchors: [\n",
            "            (\n                commit: \"new\",\n                about: \"the anchor\",\n                figures: [\n",
            &figure("desktop-low", "gpu frame", "P95", 8.0, ", studio: Some(9.9)"),
            &figure("desktop-low", "cpu frame", "P95", 2.0, ""),
            &figure("desktop-low", "secondary motion", "Worst", 1.57, ""),
            &figure("desktop-low", RESTART, "Worst", 7.88, ""),
            &figure("mobile-low", "gpu frame", "P95", 3.6, ""),
            "                (run: \"no-such-run\", tier: \"desktop-low\", row: \"gpu frame\", at: P95, macbook: 1.0, source: \"a record\"),\n",
            "                ],\n            ),\n",
            "            (\n                commit: \"old\",\n                about: \"\",\n                figures: [\n",
            &figure("desktop-low", "gpu frame", "P95", 7.0, ""),
            "                ],\n            ),\n        ],\n",
            "        borrowed: [\n            (run: \"walk\", from: \"district-fight\", why: \"a lender\"),\n        ],\n",
            "    ),\n)\n",
        ]
        .concat()
    }

    fn filled(logs: &Path, commit: &str) -> Result<Filled, String> {
        let manifest = manifest();
        let text = reference();
        let parsed = Reference::parse(&text).unwrap();
        let inputs =
            Inputs { manifest: &manifest, logs, baseline: None, reference: None, commit, smoke: false };
        fill(&inputs, &parsed, &text)
    }

    /// Each figure is the median of the valid rounds, the CPU's rows and the restart's too: a round the display's
    /// lock or a busy start voids counts on no row. The figure that had a `studio` takes the new one; another
    /// anchor's lines, and a tier or run the manifest hasn't, keep theirs.
    #[test]
    fn a_figure_is_the_median_of_the_valid_rounds_on_every_row() {
        let logs = folder(
            "median",
            &[
                (1, round(2000.0, [2000.0, 2400.0, 3000.0], 0.04, 7500.0, false), 2.0),
                (2, round(2200.0, [2100.0, 2600.0, 3100.0], 0.06, 7600.0, false), 2.5),
                (3, round(9000.0, [9000.0, 9900.0, 9999.0], 0.25, 9999.0, false), 2.0),
                (4, round(9000.0, [9000.0, 9900.0, 9999.0], 0.02, 9999.0, true), 12.0),
            ],
        );
        let filled = filled(&logs, "new").unwrap();
        let reread = Reference::parse(&filled.text).unwrap();
        let studio = |anchor: usize, figure: usize| reread.anchors[anchor].figures[figure].studio;
        assert_eq!(studio(0, 0), Some(2.5), "gpu frame p95: (2.4 + 2.6) / 2, r3's lock and r4's load void");
        assert_eq!(studio(0, 1), Some(2.1), "cpu frame p95, the void rounds left out too");
        assert_eq!(studio(0, 2), Some(1.5), "the worst secondary-motion frame");
        assert_eq!(studio(0, 3), Some(7.55), "the restart from v0.2.0's phase line");
        assert_eq!(studio(0, 4), None, "a tier the manifest has not");
        assert_eq!((studio(0, 5), studio(1, 0)), (None, None), "another manifest's, another anchor's");
        assert_eq!((filled.filled, filled.unread), (4, 0));
        assert!(filled.table.contains("2 another manifest's"), "{}", filled.table);
        assert!(filled.table.contains(
            "| `district-fight` | desktop-low | gpu frame | p95 | 8 | 2.5 | 0.312 | r1, r2 | r3, r4 |"
        ));
        assert!(filled.text.contains("source: \"a record\", studio: Some(2.5)),\n"), "{}", filled.text);
        assert!(!filled.text.contains("9.9"), "the old figure is replaced");
        // Run again on its own output, it writes the same.
        let manifest = manifest();
        let inputs = Inputs {
            manifest: &manifest,
            logs: &logs,
            baseline: None,
            reference: None,
            commit: "new",
            smoke: false,
        };
        assert_eq!(fill(&inputs, &reread, &filled.text).unwrap().text, filled.text);
        // The last anchor's figures end at its list, whatever follows it (the borrowings name runs too).
        let old = Reference::parse(&self::filled(&logs, "old").unwrap().text).unwrap();
        assert_eq!(old.anchors[1].figures[0].studio, Some(2.5));
        let _ = std::fs::remove_dir_all(&logs);
    }

    /// B3's form of the restart row is read where a log has it, and a unit with every round void reads nothing and
    /// loses the `studio` it had.
    #[test]
    fn the_restart_reads_b3s_row_and_a_void_unit_reads_nothing() {
        let logs = folder("restart", &[(1, round(2000.0, [2000.0, 2400.0, 3000.0], 0.04, 5.8, true), 2.0)]);
        let reread = Reference::parse(&filled(&logs, "new").unwrap().text).unwrap();
        assert_eq!(reread.anchors[0].figures[3].studio, Some(0.0058));
        let void = folder("void", &[(1, round(2000.0, [2000.0, 2400.0, 3000.0], 0.3, 7500.0, false), 2.0)]);
        let filled = filled(&void, "new").unwrap();
        assert_eq!((filled.filled, filled.unread, filled.dropped), (0, 4, 1));
        assert!(filled.table.contains("no valid round"));
        // The figure that had a `studio` loses it: every round here is void, so it is no reading these rounds give.
        assert!(filled.table.contains("no valid round; its old 9.9 dropped"), "{}", filled.table);
        assert!(!filled.text.contains("9.9"), "{}", filled.text);
        assert!(Reference::parse(&filled.text).unwrap().anchors[0].figures[0].studio.is_none());
        let _ = std::fs::remove_dir_all(&logs);
        let _ = std::fs::remove_dir_all(&void);
    }

    /// A figure keeps its `studio` where no round read its row: a unit the folder holds no round of, and a row
    /// that only a void round lacking it could have read.
    #[test]
    fn a_row_no_round_read_keeps_its_studio() {
        let empty = folder("empty", &[]);
        let filled = filled(&empty, "new").unwrap();
        assert_eq!((filled.filled, filled.unread, filled.dropped), (0, 4, 0));
        assert_eq!(Reference::parse(&filled.text).unwrap().anchors[0].figures[0].studio, Some(9.9));
        assert!(!filled.table.contains("its old"), "{}", filled.table);
        // A void round with no restart line: the GPU frame it read loses its `studio`, the restart keeps its own.
        let log = round(2000.0, [2000.0, 2400.0, 3000.0], 0.3, 7500.0, false);
        let log: String =
            log.lines().filter(|line| !line.contains("restart_us")).map(|line| format!("{line}\n")).collect();
        let void = folder("unread-row", &[(1, log, 2.0)]);
        let manifest = manifest();
        let text = reference().replace(
            "macbook: 7.88, source: \"a record\")",
            "macbook: 7.88, source: \"a record\", studio: Some(7.5))",
        );
        let parsed = Reference::parse(&text).unwrap();
        let inputs = Inputs {
            manifest: &manifest,
            logs: &void,
            baseline: None,
            reference: None,
            commit: "new",
            smoke: false,
        };
        let filled = fill(&inputs, &parsed, &text).unwrap();
        let figures = &Reference::parse(&filled.text).unwrap().anchors[0].figures;
        assert_eq!((figures[0].studio, figures[3].studio), (None, Some(7.5)), "{}", filled.text);
        assert_eq!((filled.unread, filled.dropped), (4, 1));
        let _ = std::fs::remove_dir_all(&empty);
        let _ = std::fs::remove_dir_all(&void);
    }

    /// An arm's figure reads that arm's rounds alone; a round the folder holds past the manifest's count counts
    /// as its own do; and the worst frame is the median of the rounds' worsts, not their worst.
    #[test]
    fn an_arm_reads_its_own_rounds_and_extra_rounds_count() {
        let dir = std::env::temp_dir().join(format!("sapphire-studio-arms-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let write = |arm: &str, number: u32, gpu_p95: f64, worst: &str| {
            let log = round(2000.0, [2000.0, gpu_p95, 3000.0], 0.04, 7500.0, false)
                .replace("worst_us=\"1500\"", &format!("worst_us=\"{worst}\""));
            let unit = format!("district-fight.desktop-low.{arm}.r{number}");
            std::fs::write(dir.join(format!("{unit}.log")), log).unwrap();
            std::fs::write(
                dir.join(format!("{unit}.status")),
                "exit=0\ntimed_out=false\nseconds=30.0\nload=2.0\n",
            )
            .unwrap();
        };
        // The manifest has two rounds; r3 of `on` is an extra one, taken again past them.
        write("on", 1, 2400.0, "1000");
        write("on", 2, 2600.0, "4000");
        write("on", 3, 3000.0, "1500");
        write("off", 1, 1900.0, "900");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/scale/fixtures/reference/scale.ron");
        let manifest = ScaleBench::parse(&std::fs::read_to_string(path).unwrap().replace(
            "read: [Cpu, Gpu],",
            "read: [Cpu, Gpu],\n                variants: [(name: \"on\", args: []), (name: \"off\", args: [\"--off\"])],",
        ))
        .unwrap();
        let figure = |arm: &str, row: &str, at: &str, macbook: f64| {
            format!(
                "                (run: \"district-fight\", arm: Some(\"{arm}\"), tier: \"desktop-low\", row: \"{row}\", \
                 at: {at}, macbook: {macbook}, source: \"a record\"),\n"
            )
        };
        let text = [
            "(\n    type: \"sapphire::testkit::Reference\",\n    version: 1,\n    data: (\n        anchors: [\n",
            "            (\n                commit: \"new\",\n                about: \"\",\n                figures: [\n",
            &figure("on", "gpu frame", "P95", 8.0),
            &figure("on", "secondary motion", "Worst", 1.57),
            &figure("off", "gpu frame", "P95", 7.0),
            "                ],\n            ),\n        ],\n    ),\n)\n",
        ]
        .concat();
        let parsed = Reference::parse(&text).unwrap();
        let inputs = Inputs {
            manifest: &manifest,
            logs: &dir,
            baseline: None,
            reference: None,
            commit: "new",
            smoke: false,
        };
        let filled = fill(&inputs, &parsed, &text).unwrap();
        let reread = Reference::parse(&filled.text).unwrap();
        let studio = |figure: usize| reread.anchors[0].figures[figure].studio;
        assert_eq!(studio(0), Some(2.6), "the median of r1, r2 and the extra r3");
        assert_eq!(studio(1), Some(1.5), "the median of the worsts 1.0, 4.0 and 1.5, not their worst");
        assert_eq!(studio(2), Some(1.9), "`off` reads its own round alone");
        assert!(filled.table.contains("| `district-fight on` | desktop-low | gpu frame | p95 | 8 | 2.6 | 0.325 | r1, r2, r3 | none |"), "{}", filled.table);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An anchor the reference doesn't hold, or a figure line that doesn't follow the document, is an error.
    #[test]
    fn a_missing_anchor_or_lines_out_of_step_are_refused() {
        let logs = folder("refused", &[]);
        assert!(filled(&logs, "elsewhere").unwrap_err().contains("no anchor"));
        let manifest = manifest();
        let text = reference();
        let parsed = Reference::parse(&text).unwrap();
        let inputs = Inputs {
            manifest: &manifest,
            logs: &logs,
            baseline: None,
            reference: None,
            commit: "new",
            smoke: false,
        };
        let swapped = text.replacen("row: \"cpu frame\"", "row: \"gpu main\"", 1);
        assert!(fill(&inputs, &parsed, &swapped).unwrap_err().contains("isn't the figure"));
        let _ = std::fs::remove_dir_all(&logs);
    }
}
