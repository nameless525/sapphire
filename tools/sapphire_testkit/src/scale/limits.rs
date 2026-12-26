//! A window's load limits (M6 Z3): `<batch>/load-limits.ron`, beside the logs, never in a manifest, so writing it
//! moves neither the commit nor the batch's folder (`target/bench-scale/<commit>/`, keyed by the tree).
//!
//! A bench's own threads lift the one-minute load it leaves, so a timed unit's end can't be held to the bound a
//! sitting starts at (`load_bound`, 8, what `slot --load 8` waits for), nor can the start of the unit after it,
//! read the moment the one before ended. `bench-scale calibrate` reads the end loads of each tier and kind's first
//! sitting (the plan puts those first, [`ScaleBench::sittings`]) and writes one limit for each: the highest, plus 2,
//! and never under the start's bound. The report then voids a unit's round where it ended over its kind's limit,
//! or where it started over it after another unit of its sitting (the sitting's first stays held to the bound);
//! with no file it holds every start to the bound and only says an end that was over it.
//!
//! **What it can't catch:** a light job beside the bench, lifting the load by 1 to 4, stays under a limit the
//! bench's own threads set; and a build that starts and ends inside one unit may leave the load low at both ends.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use serde::{Deserialize, Serialize};

use super::manifest::{Kind, ScaleBench, Smoke};
use super::status::Status;

/// The file's name, in the batch's folder (`logs/`, or `probes/` for the probes).
pub const FILE: &str = "load-limits.ron";

/// What a limit is over the highest end its calibrating sitting read.
pub const HEADROOM: f32 = 2.0;

/// The limits as written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::testkit"]
#[serde(deny_unknown_fields)]
pub struct LoadLimits {
    /// One for each tier and kind whose calibrating sitting ran.
    pub limits: Vec<Limit>,
}

impl Versioned for LoadLimits {
    /// 1: M6 Z3.
    const VERSION: u32 = 1;
}

/// One tier and kind's limit, with where it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Limit {
    pub tier: String,
    pub kind: Kind,
    /// The highest load a unit of the calibrating sitting ended at.
    pub highest: f32,
    /// `max(load_bound, highest + HEADROOM)`.
    pub limit: f32,
    /// The calibrating sitting's number in the plan, from 1.
    pub sitting: usize,
    /// Units whose end raised the limit (`calibrate --with`), each checked as the report's stop rule names one: its
    /// round in the folder and its copy in `void/` both complete, both starts within their bound and both ends over
    /// the sitting's limit. Reproduced twice from quiet starts, their ends are trusted past the ceiling.
    #[serde(default)]
    pub with: Vec<With>,
}

/// A unit whose end raised its tier and kind's limit, and that end (the higher of its two).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct With {
    pub unit: String,
    pub end: f32,
}

impl Limit {
    /// Whether its calibrating sitting's own highest end is over the manifest's ceiling (`load_limit_ceiling`, what a
    /// build reads): the machine may have been busy as it ran, so the report fails while it stands. A `--with`
    /// end isn't read here: it was reproduced twice from quiet starts.
    pub fn suspect(&self, manifest: &ScaleBench) -> bool {
        self.highest > manifest.load_limit_ceiling
    }

    /// "fights desktop-high 22.0 (highest end 20.0, sitting 1)", as the report prints it, and each `--with` unit:
    /// "; with nature-storm-effects… at 14.2, voided twice by its end alone".
    pub fn describe(&self) -> String {
        let with: String = self
            .with
            .iter()
            .map(|with| format!("; with {} at {:.1}, voided twice by its end alone", with.unit, with.end))
            .collect();
        format!(
            "{} {} {:.1} (highest end {:.1}, sitting {}{with})",
            self.kind.name(),
            self.tier,
            self.limit,
            self.highest,
            self.sitting
        )
    }
}

impl LoadLimits {
    /// `<folder>/load-limits.ron`, or `None` where there's none or it can't be read (said on stderr).
    pub fn read(folder: &Path) -> Option<Self> {
        Self::load(folder).unwrap_or_else(|error| {
            eprintln!("warning: {error}; no load limit holds");
            None
        })
    }

    /// `<folder>/load-limits.ron`, `None` where there's none, or why it can't be read.
    fn load(folder: &Path) -> Result<Option<Self>, String> {
        let path = folder.join(FILE);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("{} can't be read ({error})", path.display())),
        };
        let limits = sapphire_serialize::from_ron(&text)
            .map_err(|error| format!("{} can't be read ({error})", path.display()))?;
        Ok(Some(limits))
    }

    /// The limit of `kind` on the tier called `tier`, where its calibrating sitting ran.
    pub fn limit(&self, tier: &str, kind: Kind) -> Option<f32> {
        self.limits.iter().find(|limit| limit.tier == tier && limit.kind == kind).map(|limit| limit.limit)
    }
}

/// What a unit's start and end are held to (M6 Z3): the start to the manifest's bound where the unit opened its
/// sitting, else to its kind's limit on its tier; the end to that limit. With no limit for its kind, its start is
/// held to the bound and its end to nothing.
pub fn bounds(
    manifest: &ScaleBench,
    limits: Option<&LoadLimits>,
    tier: &str,
    kind: Kind,
    opened: bool,
) -> (f32, Option<f32>) {
    let limit = limits.and_then(|limits| limits.limit(tier, kind));
    let start = if opened { manifest.load_bound } else { limit.unwrap_or(manifest.load_bound) };
    (start, limit)
}

/// What makes `unit` one the report's stop rule names (after M6 Z3's review): its round in `out` and its copy
/// in `out/void/` both complete, both starts within their bound (8 where it opened its sitting, else `limit`) and
/// both ends over `limit`, its tier and kind's. Returns the two ends, the folder's then `void/`'s, or why not.
pub fn voided_twice_by_its_end(
    manifest: &ScaleBench,
    limit: Option<f32>,
    out: &Path,
    name: &str,
) -> Result<(f64, f64), String> {
    let limit = limit.ok_or("its tier and kind are uncalibrated")?;
    let check = |folder: &Path, which: &str| -> Result<f64, String> {
        let status = Status::read(folder, name)
            .filter(Status::complete)
            .ok_or_else(|| format!("its round in {which} isn't complete"))?;
        let bound = if status.opened { manifest.load_bound } else { limit };
        match status.load {
            Some(load) if load <= f64::from(bound) => {}
            Some(load) => {
                return Err(format!("its round in {which} started at {load:.1}, over its bound of {bound}"));
            }
            None => return Err(format!("its round in {which} read no start load")),
        }
        match status.load_end {
            Some(end) if end > f64::from(limit) => Ok(end),
            Some(end) => {
                Err(format!("its round in {which} ended at {end:.1}, within the limit of {limit:.1}"))
            }
            None => Err(format!("its round in {which} read no end load")),
        }
    };
    Ok((check(out, "the folder")?, check(&out.join("void"), "void/")?))
}

/// Reads the end loads of each tier and kind's calibrating sitting in `out` and writes `<out>/load-limits.ron`
/// (`bench-scale calibrate`). Returns what it wrote, a line each, and the tiers and kinds left uncalibrated, each
/// with why: its sitting hasn't run whole, the OS read no end load, or the unit that opened it started over the
/// manifest's bound or with no load read (after M6 Z3's review), so its ends say nothing of a quiet machine: that
/// sitting goes to `void/` and runs again.
///
/// Each unit `with` names (`calibrate --with`), and each the file already holds, raises its tier and kind's limit to
/// its end plus 2 where [`voided_twice_by_its_end`] holds against the sitting's own limit (after M6 Z3's review). One
/// named here that doesn't is refused, with why; one carried from the file that no longer does is dropped, said. Fails
/// where no tier and kind is calibrated.
pub fn calibrate(
    manifest: &ScaleBench,
    out: &Path,
    smoke: Option<Smoke>,
    with: &[String],
) -> Result<String, String> {
    let mut limits = LoadLimits::default();
    let mut text = String::new();
    let mut missing = Vec::new();
    let units = manifest.units(smoke);
    for name in with {
        if !units.iter().any(|unit| unit.name == *name) {
            return Err(format!("--with {name:?}: the manifest has no timed unit of that name"));
        }
    }
    // Earlier `--with` units, carried forward and checked again.
    let carried: Vec<String> = LoadLimits::read(out)
        .map(|old| old.limits.into_iter().flat_map(|limit| limit.with).map(|with| with.unit).collect())
        .unwrap_or_default();
    for (index, sitting) in
        manifest.sittings(smoke).iter().enumerate().filter(|(_, sitting)| sitting.calibrates)
    {
        let tier = &manifest.tiers[sitting.tier].name;
        let what = format!("sitting {} ({} on {tier})", index + 1, sitting.kind.name());
        let statuses: Option<Vec<Status>> =
            sitting.units.iter().map(|unit| Status::read(out, &unit.name).filter(Status::complete)).collect();
        let Some(statuses) = statuses else {
            missing.push(format!("{what}: hasn't run whole"));
            continue;
        };
        // A paused sitting may have opened more than once. Each invocation must
        // have started quiet, or none of the ends can calibrate a later sitting.
        let marked = statuses.iter().any(|status| status.opened);
        let before = missing.len();
        for (index, (unit, status)) in sitting.units.iter().zip(&statuses).enumerate() {
            if !status.opened && (marked || index != 0) {
                continue;
            }
            let problem = match status.load {
                Some(load) if (0.0..=f64::from(manifest.load_bound)).contains(&load) => continue,
                Some(load) if load.is_finite() && load >= 0.0 => {
                    format!("started at a load of {load:.1}, over {}", manifest.load_bound)
                }
                _ => "no start load read".into(),
            };
            missing.push(format!(
                "{what}: {} opened it, {problem}. Move its files to void/ and run it again",
                unit.name
            ));
        }
        if missing.len() != before {
            continue;
        }
        let Some(highest) =
            statuses.iter().try_fold(0.0_f64, |high, status| Some(high.max(status.load_end?)))
        else {
            missing.push(format!("{what}: no end load read for at least one unit"));
            continue;
        };
        #[allow(clippy::cast_possible_truncation, reason = "a load, to a hundredth")]
        let highest = highest as f32;
        let limit = manifest.load_bound.max(highest + HEADROOM);
        limits.limits.push(Limit {
            tier: tier.clone(),
            kind: sitting.kind,
            highest,
            limit,
            sitting: index + 1,
            with: Vec::new(),
        });
    }
    // Each `--with` unit, named now or carried, checked against its sitting's own limit.
    let mut named: Vec<(&String, bool)> = with.iter().map(|name| (name, true)).collect();
    named.extend(carried.iter().map(|name| (name, false)));
    let mut seen = std::collections::BTreeSet::new();
    named.retain(|&(name, _)| seen.insert(name));
    for (name, asked) in named {
        let Some(unit) = units.iter().find(|unit| unit.name == *name) else {
            let _ = writeln!(text, "dropped  --with {name}: the manifest no longer has it");
            continue;
        };
        let (tier, kind) = (&manifest.tiers[unit.tier].name, manifest.runs[unit.run].kind());
        let found = limits.limits.iter_mut().find(|limit| limit.tier == *tier && limit.kind == kind);
        let sitting_limit = found.as_ref().map(|limit| manifest.load_bound.max(limit.highest + HEADROOM));
        match (voided_twice_by_its_end(manifest, sitting_limit, out, name), found) {
            (Ok((now, before)), Some(limit)) => {
                #[allow(clippy::cast_possible_truncation, reason = "a load, to a hundredth")]
                let end = now.max(before) as f32;
                limit.with.push(With { unit: name.clone(), end });
                limit.limit = limit.limit.max(end + HEADROOM);
            }
            (result, _) => {
                let why = result.err().unwrap_or_else(|| "its tier and kind are uncalibrated".to_owned());
                if asked {
                    return Err(format!(
                        "--with {name}: not a unit voided twice by its end alone: {why}; the report names each one"
                    ));
                }
                let _ = writeln!(text, "dropped  --with {name}, carried from the last calibration: {why}");
            }
        }
    }
    for limit in &limits.limits {
        let _ = writeln!(text, "{}", limit.describe());
        if limit.suspect(manifest) {
            let _ = writeln!(
                text,
                "suspect: its sitting's highest end is over {}, what a build reads; the report fails while it \
                 stands: move sitting {} to void/, run it again and calibrate again",
                manifest.load_limit_ceiling, limit.sitting
            );
        }
    }
    if limits.limits.is_empty() {
        // No limit stands from an earlier calibration either: the sittings it came from may be in `void/`.
        let _ = fs::remove_file(out.join(FILE));
        return Err(format!("no tier and kind is calibrated in {}: {}", out.display(), missing.join("; ")));
    }
    let written = sapphire_serialize::to_ron(&limits).map_err(|error| error.to_string())?;
    let path = out.join(FILE);
    fs::write(&path, written).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    let _ = writeln!(text, "wrote {}", path.display());
    if !missing.is_empty() {
        let _ = writeln!(
            text,
            "not calibrated, so their ends only warn: {}; then calibrate again",
            missing.join("; ")
        );
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// The plan puts each tier and kind's first sitting ahead of the rest, one each, and `calibrate` writes each one's
    /// limit as its units' highest end plus 2, never under 8; a tier and kind whose sitting hasn't run keeps none, so
    /// its ends only warn (after M6 Z3's review).
    #[test]
    fn calibrating_writes_a_limit_a_tier_and_kind_from_their_first_sitting() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let sittings = manifest.sittings(None);
        let calibrating = sittings.iter().take_while(|sitting| sitting.calibrates).count();
        assert!(
            sittings[calibrating..].iter().all(|sitting| !sitting.calibrates),
            "calibrating sittings go first"
        );
        let kinds: BTreeSet<(usize, Kind)> =
            sittings.iter().map(|sitting| (sitting.tier, sitting.kind)).collect();
        assert_eq!(calibrating, kinds.len(), "one a tier and kind");
        assert!(
            kinds.iter().any(|(_, kind)| *kind == Kind::Fights)
                && kinds.iter().any(|(_, kind)| *kind == Kind::Nature)
        );
        for sitting in &sittings {
            assert!(sitting.units.iter().all(|unit| manifest.runs[unit.run].kind() == sitting.kind));
        }

        let folder = std::env::temp_dir().join(format!("testkit_calibrate_{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert!(
            calibrate(&manifest, &folder, None, &[]).unwrap_err().contains("no tier and kind is calibrated")
        );
        // Every calibrating sitting but the last ran: the first ends at 3 to 5 (limit 8), the rest at up to 9.5.
        for (index, sitting) in sittings[..calibrating - 1].iter().enumerate() {
            for (number, unit) in sitting.units.iter().enumerate() {
                let end = if index == 0 { 3.0 + number.min(2) as f64 } else { 9.5 - number as f64 * 0.5 };
                let status = Status {
                    exit: Some(0),
                    timed_out: false,
                    seconds: 60.0,
                    load: Some(2.0),
                    load_end: Some(end),
                    opened: number == 0,
                    command: String::new(),
                };
                status.write(&folder, &unit.name).unwrap();
            }
        }
        let said = calibrate(&manifest, &folder, None, &[]).unwrap();
        let limits = LoadLimits::read(&folder).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(limits.limits.len(), calibrating - 1, "{said}");
        let first = &sittings[0];
        let tier = |sitting: &super::super::manifest::Sitting| manifest.tiers[sitting.tier].name.clone();
        assert_eq!(limits.limit(&tier(first), first.kind), Some(8.0), "never under the start's bound");
        let second = &sittings[1];
        assert_eq!(limits.limit(&tier(second), second.kind), Some(11.5));
        let last = &sittings[calibrating - 1];
        assert_eq!(limits.limit(&tier(last), last.kind), None);
        assert!(said.contains("not calibrated, so their ends only warn"), "{said}");
    }

    /// Writes a complete status for each unit of `sitting`, the first opening it at `start`, the ends from `ends`.
    fn ran(folder: &Path, sitting: &super::super::manifest::Sitting, start: Option<f64>, ends: &[f64]) {
        for (number, unit) in sitting.units.iter().enumerate() {
            let status = Status {
                exit: Some(0),
                timed_out: false,
                seconds: 60.0,
                load: if number == 0 { start } else { Some(ends[0]) },
                load_end: Some(ends[number % ends.len()]),
                opened: number == 0,
                command: String::new(),
            };
            status.write(folder, &unit.name).unwrap();
        }
    }

    /// Calibration doesn't trust a busy sitting (after M6 Z3's review): one whose first unit started over 8, or with
    /// no load read, sets no limit and says why; one that started quiet but ended over the ceiling (13, what a build
    /// reads) sets a limit marked suspect, which fails the report.
    #[test]
    fn a_busy_calibrating_sitting_sets_no_limit_and_a_high_one_is_suspect() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let sittings = manifest.sittings(None);
        let folder = std::env::temp_dir().join(format!("testkit_busy_calibration_{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        ran(&folder, &sittings[0], Some(3.0), &[6.0, 7.0, 10.0]);
        let last = &sittings[0].units.last().unwrap().name;
        let mut incomplete = Status::read(&folder, last).unwrap();
        incomplete.load_end = None;
        incomplete.write(&folder, last).unwrap();
        assert!(calibrate(&manifest, &folder, None, &[]).unwrap_err().contains("no end load"));
        // The reviewer's case: the first unit started at 12, and every unit ended at 18 to 20.
        ran(&folder, &sittings[0], Some(12.0), &[18.0, 19.0, 20.0]);
        let busy = calibrate(&manifest, &folder, None, &[]).unwrap_err();
        assert!(busy.contains("sitting 1") && busy.contains("started at a load of 12.0, over 8"), "{busy}");
        assert!(!folder.join(FILE).exists());
        ran(&folder, &sittings[1], None, &[4.0]);
        ran(&folder, &sittings[2], Some(3.0), &[18.0, 19.0, 20.0]);
        let said = calibrate(&manifest, &folder, None, &[]).unwrap();
        let limits = LoadLimits::read(&folder).unwrap();
        assert!(said.contains("sitting 2") && said.contains("no start load read"), "{said}");
        assert_eq!(limits.limits.len(), 1, "{said}");
        let high = &limits.limits[0];
        assert_eq!((high.sitting, high.highest, high.limit), (3, 20.0, 22.0));
        assert!(high.suspect(&manifest) && said.contains("suspect"), "{said}");
        assert!(high.describe().ends_with("22.0 (highest end 20.0, sitting 3)"), "{}", high.describe());
        // Quiet again: the same sitting run again ends at 6 to 9, and nothing is suspect.
        ran(&folder, &sittings[2], Some(3.0), &[6.0, 9.0]);
        calibrate(&manifest, &folder, None, &[]).unwrap();
        let limits = LoadLimits::read(&folder).unwrap();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!((limits.limits[0].highest, limits.limits[0].limit), (9.0, 11.0));
        assert!(!limits.limits[0].suspect(&manifest));
    }

    #[test]
    fn each_resumption_must_start_quiet_before_its_ends_can_calibrate() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let sitting =
            manifest.sittings(None).into_iter().find(|s| s.calibrates && s.units.len() > 1).unwrap();
        let folder = std::env::temp_dir().join(format!("testkit_resumed_calibration_{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for unit in &sitting.units[1..] {
            ran(&folder, &sitting, Some(2.0), &[5.0, 12.0]);
            let mut resumed = Status::read(&folder, &unit.name).unwrap();
            resumed.opened = true;
            for load in [Some(10.0), None] {
                resumed.load = load;
                resumed.write(&folder, &unit.name).unwrap();
                let error = calibrate(&manifest, &folder, None, &[]).unwrap_err();
                assert!(error.contains(&unit.name), "{error}");
                assert!(LoadLimits::read(&folder).is_none());
            }
            resumed.load = Some(8.0);
            resumed.write(&folder, &unit.name).unwrap();
            calibrate(&manifest, &folder, None, &[]).unwrap();
            assert_eq!(LoadLimits::read(&folder).unwrap().limits[0].limit, 14.0);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Each tier and kind's heaviest run is in its calibrating sitting, and every unit an exit test judges or reads
    /// opens its sitting, on every tier, in both manifests (after M6 Z3's review and its third and fourth rulings):
    /// `nature-fight` opens a fights sitting of its own, held to the manifest's bound, and so do exit test 3's
    /// `fight-ships` and its cut-in's pair (M6 B10c).
    #[test]
    fn the_heaviest_run_calibrates_and_every_judged_unit_opens_its_sitting() {
        for manifest in [
            ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap(),
            ScaleBench::parse(include_str!("../../../../bench/probes.ron")).unwrap(),
        ] {
            let sittings = manifest.sittings(None);
            let calibrating = sittings.iter().take_while(|sitting| sitting.calibrates).count();
            assert!(
                sittings[calibrating..].iter().all(|sitting| !sitting.calibrates),
                "calibrating sittings go first"
            );
            let mut judged = 0;
            for unit in manifest.units(None).iter().filter(|unit| manifest.runs[unit.run].opens_sitting()) {
                let held = sittings.iter().find(|sitting| sitting.units.contains(unit)).unwrap();
                let first = &held.units[0];
                assert_eq!(
                    (first.run, first.round),
                    (unit.run, unit.round),
                    "{} opens its sitting on {}",
                    unit.name,
                    manifest.tiers[unit.tier].name
                );
                // A pair's arms share it.
                let arms = manifest.units(None).into_iter().filter(|other| {
                    (other.run, other.tier, other.round) == (unit.run, unit.tier, unit.round)
                });
                assert!(arms.into_iter().all(|arm| held.units.contains(&arm)) || held.units.len() == 1);
                judged += 1;
            }
            assert!(judged > 0, "{} judges something", manifest.title());
            for calibrating in sittings.iter().filter(|sitting| sitting.calibrates) {
                let mut seconds: std::collections::BTreeMap<usize, u32> = std::collections::BTreeMap::new();
                for unit in manifest.units(None).iter().filter(|unit| {
                    unit.round == 1
                        && !manifest.runs[unit.run].paced()
                        && unit.tier == calibrating.tier
                        && manifest.runs[unit.run].kind() == calibrating.kind
                }) {
                    *seconds.entry(unit.run).or_default() += unit.seconds;
                }
                let most = seconds.values().max().unwrap();
                assert!(
                    calibrating.units.iter().any(|unit| seconds.get(&unit.run) == Some(most)),
                    "a heaviest run calibrates {} on {}",
                    calibrating.kind.name(),
                    manifest.tiers[calibrating.tier].name
                );
            }
        }
        let batch = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let sittings = batch.sittings(None);
        for name in ["nature-fight"].into_iter().chain(crate::scale::manifest::EXIT_TEST_3) {
            let run = batch.runs.iter().position(|run| run.name == name).unwrap();
            let opened = sittings.iter().filter(|sitting| sitting.units[0].run == run).count();
            assert_eq!(opened, batch.tiers.len() * 2, "{name} opens a sitting on every tier, each round");
        }
    }

    /// A folder without the file is uncalibrated; a file that's there and can't be read is an error, to say.
    #[test]
    fn a_limits_file_that_cannot_be_read_is_not_an_absent_one() {
        let folder = std::env::temp_dir().join(format!("testkit_unread_limits_{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(LoadLimits::load(&folder), Ok(None));
        let path = folder.join(FILE);
        for unread in [&b"(limits: "[..], &[0xff, 0xfe]] {
            fs::write(&path, unread).unwrap();
            let error = LoadLimits::load(&folder).expect_err("the file is there");
            assert!(error.contains(&path.display().to_string()), "{error}");
            assert_eq!(LoadLimits::read(&folder), None);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    /// `calibrate --with` takes only a unit the report's stop rule names, and trusts its end past the ceiling; a
    /// later `calibrate` keeps it, checked again (after M6 Z3's review).
    #[test]
    fn calibrating_with_a_unit_checks_it_trusts_it_and_keeps_it() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let sittings = manifest.sittings(None);
        let folder = std::env::temp_dir().join(format!("testkit_calibrate_with_{}", std::process::id()));
        fs::create_dir_all(folder.join("void")).unwrap();
        // Sitting 1 ran quiet, ending at 6 to 9: a limit of 11.
        ran(&folder, &sittings[0], Some(2.0), &[6.0, 9.0]);
        let (tier, kind) = (sittings[0].tier, sittings[0].kind);
        let later = sittings[1..]
            .iter()
            .find(|sitting| !sitting.calibrates && (sitting.tier, sitting.kind) == (tier, kind))
            .unwrap();
        let unit = later.units.last().unwrap().name.clone();
        let status = |load: f64, load_end: f64| Status {
            exit: Some(0),
            timed_out: false,
            seconds: 60.0,
            load: Some(load),
            load_end: Some(load_end),
            opened: false,
            command: String::new(),
        };
        let with = |names: &[&str]| {
            let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
            calibrate(&manifest, &folder, None, &names)
        };
        status(9.0, 14.2).write(&folder, &unit).unwrap();
        // No copy in `void/`: refused.
        let refused = with(&[&unit]).unwrap_err();
        assert!(
            refused.contains("not a unit voided twice") && refused.contains("void/ isn't complete"),
            "{refused}"
        );
        // Its copy in `void/` started over its bound (11, a later unit's): refused.
        status(12.0, 13.9).write(&folder.join("void"), &unit).unwrap();
        let refused = with(&[&unit]).unwrap_err();
        assert!(refused.contains("started at 12.0, over its bound of 11"), "{refused}");
        // Both quiet starts, both ends over 11: taken, trusted past the ceiling of 13.
        status(10.0, 13.9).write(&folder.join("void"), &unit).unwrap();
        let said = with(&[&unit, &unit]).unwrap();
        let read = |folder: &Path| LoadLimits::read(folder).unwrap().limits.into_iter().next().unwrap();
        let limit = read(&folder);
        assert_eq!(limit.with.len(), 1);
        assert_eq!((limit.highest, limit.limit), (9.0, 16.2), "{said}");
        assert!(!limit.suspect(&manifest), "a checked end isn't suspect");
        assert!(
            limit.describe().contains(&format!("with {unit} at 14.2, voided twice by its end alone")),
            "{said}"
        );
        // Calibrating again keeps it, checked again.
        with(&[]).unwrap();
        assert_eq!(read(&folder).with, limit.with);
        // Its copy gone from `void/`, the next calibration drops it and says so.
        fs::remove_file(folder.join("void").join(format!("{unit}.status"))).unwrap();
        let said = with(&[]).unwrap();
        assert!(said.contains(&format!("dropped  --with {unit}")), "{said}");
        assert!(read(&folder).with.is_empty() && read(&folder).limit == 11.0);
        // A unit of a tier and kind not calibrated is refused, said.
        let elsewhere = sittings[1].units[0].name.clone();
        let refused = with(&[&elsewhere]).unwrap_err();
        fs::remove_dir_all(&folder).unwrap();
        assert!(refused.contains("its tier and kind are uncalibrated"), "{refused}");
    }

    /// A sitting's first unit is held to the manifest's bound as it starts; a later one, and every end, to its kind's
    /// limit; with no limit, a start to the bound and an end to nothing.
    #[test]
    fn a_later_unit_is_held_to_its_kinds_limit() {
        let manifest = ScaleBench::parse(include_str!("../../../../bench/scale.ron")).unwrap();
        let limits = LoadLimits {
            limits: vec![Limit {
                tier: "desktop-high".into(),
                kind: Kind::Fights,
                highest: 11.0,
                limit: 13.0,
                sitting: 1,
                with: Vec::new(),
            }],
        };
        assert_eq!(bounds(&manifest, Some(&limits), "desktop-high", Kind::Fights, true), (8.0, Some(13.0)));
        assert_eq!(bounds(&manifest, Some(&limits), "desktop-high", Kind::Fights, false), (13.0, Some(13.0)));
        assert_eq!(bounds(&manifest, Some(&limits), "desktop-high", Kind::Rest, false), (8.0, None));
        assert_eq!(bounds(&manifest, None, "desktop-high", Kind::Fights, false), (8.0, None));
    }
}
