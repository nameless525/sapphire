//! How long a cook took (M6 C12): the wall time of each phase of the run, and each asset's time to key and to
//! cook, read through [`sapphire_time::Stopwatch`], the cooker's only clock (rule R2).
//!
//! The times live in the [`CookReport`]'s [`CookTimings`] and in what `sapphire_pipeline cook --report`
//! prints ([`Slowest`]), and nowhere a cook writes: no cooked output, cache key, pack, release manifest, cook
//! audit or asset index holds one, and none of them reads [`CookReport::timings`]. So a cook's bytes stay the
//! same whatever its times (m6-plan's cooker rule 8; `cook`'s `a_cooks_times_reach_nothing_it_writes`).
//!
//! What a time holds:
//!
//! - **A phase** is wall time, so the phases add up to the run's. Its assets ran on up to four workers in
//!   [`Phase::Independent`] and [`Phase::Fonts`], and one at a time after them.
//! - **An asset's** key is reading its source and what it depends on, and hashing them; its cook is bringing
//!   its output up to date, from the cache or by cooking it. A cook includes any wait for the memory the
//!   cooks at once share (`CookMemory`), and a texture's chain is made by whichever of its parts a worker
//!   comes to first, the others taking it from that worker: an asset's time is its thread's, not its own
//!   work's alone.
//! - **A stage** is the sum of its assets' times, by the importer and cooker that made them, so stages run at
//!   once add up to more than the phases that held them.

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sapphire_time::Stopwatch;

use crate::cook::{Cook, CookReport, CookStatus};
use crate::zone::scatter::SCATTER_COOKER;
use crate::zone::water::WATER_COOKER;

/// How many stages and assets `cook --report` prints.
pub const SLOWEST: usize = 10;

/// A part of a cook's run, in the order a run goes through them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Phase {
    /// Scanning the tree, reading its sidecars, planning each source's assets and removing stale outputs.
    Plan,
    /// Keying and cooking every asset that reads no other's output, on the workers.
    Independent,
    /// Reading the cooked screens, then keying and cooking the fonts that hold their characters, on the
    /// workers.
    Fonts,
    /// Meshes that share another's skeleton, then clips, one at a time.
    Clips,
    /// Move sets, materials, probe grids, navmeshes and zones, one at a time.
    Dependent,
    /// Recooking a sample of the hits from their sources (`cook --verify-hits`, M6 C11).
    Verify,
    /// The checks across what cooked: strings, dialogues and screens.
    Checks,
    /// The cook audit (M6 K1, [`crate::audit`]).
    Audit,
    /// The asset index (M6 C2, [`crate::index`]).
    Index,
    /// Checking the names the code holds and packing ([`crate::pack`]).
    Pack,
    /// The game's documents beside the packs, and the release manifest.
    Ship,
}

impl Phase {
    /// What `cook --report` calls it.
    pub fn name(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Independent => "cook what reads nothing cooked",
            Self::Fonts => "fonts",
            Self::Clips => "shared skeletons and clips",
            Self::Dependent => "move sets, materials, probes, navmeshes, zones",
            Self::Verify => "recooking hits to check them",
            Self::Checks => "checks across tables and screens",
            Self::Audit => "audit",
            Self::Index => "index",
            Self::Pack => "pack",
            Self::Ship => "documents and manifest",
        }
    }
}

/// One asset's times, and the stage that made it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AssetTime {
    /// Its importer's stage name, as cache keys hold it (`gltf`, `image`, `zone document`).
    pub importer: &'static str,
    /// Its cooker's (`smesh`, `ktx2 (ktx2 0.5.0, ctt 0.6.1)`).
    pub cooker: &'static str,
    /// Making its key.
    pub key: Duration,
    /// Bringing its output up to date.
    pub cook: Duration,
}

impl AssetTime {
    /// Its key and its cook.
    pub fn total(&self) -> Duration {
        self.key + self.cook
    }

    /// Its stage as `cook --report` prints it: importer, then cooker, without the crates' versions.
    pub fn stage(&self) -> String {
        let short = |name: &'static str| name.split(" (").next().unwrap_or(name);
        format!("{} -> {}", short(self.importer), short(self.cooker))
    }
}

/// A cook's times: see the [module docs](self).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CookTimings {
    /// Each phase the run went through, in order, with its wall time.
    pub phases: Vec<(Phase, Duration)>,
    /// Each asset's, in the order of [`CookReport::assets`].
    pub assets: Vec<AssetTime>,
}

impl CookTimings {
    /// Ends `phase` on `watch`: its time is the watch's since it started or last ended a phase, and the next
    /// phase starts now.
    pub fn ended(&mut self, phase: Phase, watch: &mut Stopwatch) {
        self.phases.push((phase, watch.lap()));
    }

    /// The run's wall time, as far as its phases go.
    pub fn total(&self) -> Duration {
        self.phases.iter().map(|(_, time)| *time).sum()
    }
}

/// Which of an asset's times a [`AssetClocks::time`] adds to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Step {
    Key,
    Cook,
}

/// Each planned asset's key and cook times as threads add them, in nanoseconds.
pub(crate) struct AssetClocks(Vec<[AtomicU64; 2]>);

impl AssetClocks {
    /// Clocks for `assets` planned assets, at zero.
    pub(crate) fn new(assets: usize) -> Self {
        Self((0..assets).map(|_| [AtomicU64::new(0), AtomicU64::new(0)]).collect())
    }

    /// Runs `work` as the planned asset `index`'s `step`, adding its time.
    pub(crate) fn time<T>(&self, index: usize, step: Step, work: impl FnOnce() -> T) -> T {
        let watch = Stopwatch::start();
        let result = work();
        let nanos = u64::try_from(watch.elapsed().as_nanos()).unwrap_or(u64::MAX);
        self.0[index][step as usize].fetch_add(nanos, Ordering::Relaxed);
        result
    }

    /// The planned asset `index`'s key and cook times.
    pub(crate) fn read(&self, index: usize) -> (Duration, Duration) {
        let [key, cook] = &self.0[index];
        (
            Duration::from_nanos(key.load(Ordering::Relaxed)),
            Duration::from_nanos(cook.load(Ordering::Relaxed)),
        )
    }
}

/// What `cook --report` prints: the run's phases in order, then its slowest stages and assets, at most
/// `count` of each, ties in the report's order. Assets are named relative to the source and output roots.
pub struct Slowest<'a> {
    pub report: &'a CookReport,
    pub cook: Cook,
    pub source: &'a Path,
    pub out: &'a Path,
    pub count: usize,
}

impl fmt::Display for Slowest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { report, cook, source, out, count } = *self;
        let timings = &report.timings;
        let seconds = |time: Duration| format!("{:>8.3} s", time.as_secs_f64());
        writeln!(
            f,
            "{cook}: {} in all, {} asset(s)",
            seconds(timings.total()).trim_start(),
            report.assets.len()
        )?;
        writeln!(f, "  phases, wall time:")?;
        for (phase, time) in &timings.phases {
            writeln!(f, "  {}  {}", seconds(*time), phase.name())?;
        }
        // Keying's costs and the store's answers (M6 C11).
        let status = |wanted| report.assets.iter().filter(|asset| asset.status == wanted).count();
        writeln!(
            f,
            "  content cache: {} cooked (missed), {} from the store, {} up to date; {} hit(s) recooked to check",
            status(CookStatus::Cooked),
            status(CookStatus::Cached),
            status(CookStatus::UpToDate),
            report.verified
        )?;
        writeln!(f, "  files keys read, hashed or known by their stat, time on threads:")?;
        for (role, hashed) in [("sources", report.hashing.sources), ("outputs", report.hashing.outputs)] {
            writeln!(
                f,
                "  {}  {role}: {} hashed ({:.1} MiB), {} lookup(s) by stat",
                seconds(hashed.time),
                hashed.files,
                hashed.bytes as f64 / f64::from(1 << 20),
                hashed.by_stat
            )?;
        }

        // By first appearance, so equal times keep the report's order.
        let mut stages: Vec<(String, Duration, usize)> = Vec::new();
        for asset in &timings.assets {
            let stage = asset.stage();
            match stages.iter_mut().find(|(name, ..)| *name == stage) {
                Some((_, time, assets)) => {
                    *time += asset.total();
                    *assets += 1;
                }
                None => stages.push((stage, asset.total(), 1)),
            }
        }
        stages.sort_by_key(|(_, time, _)| std::cmp::Reverse(*time));
        writeln!(f, "  slowest stages, their assets' time on threads:")?;
        for (stage, time, assets) in stages.iter().take(count) {
            writeln!(f, "  {}  {stage} ({assets} asset(s))", seconds(*time))?;
        }

        let mut assets: Vec<usize> = (0..timings.assets.len().min(report.assets.len())).collect();
        assets.sort_by_key(|&index| std::cmp::Reverse(timings.assets[index].total()));
        let relative =
            |path: &Path, root: &Path| path.strip_prefix(root).unwrap_or(path).display().to_string();
        let line = |f: &mut fmt::Formatter<'_>, index: usize| {
            let (asset, time) = (&report.assets[index], &timings.assets[index]);
            let how = match asset.status {
                CookStatus::Cooked => "cooked",
                CookStatus::Cached => "from cache",
                CookStatus::UpToDate => "up to date",
            };
            writeln!(
                f,
                "  {}  {} -> {} ({how}; key {})",
                seconds(time.total()),
                relative(&asset.source, source),
                relative(&asset.output, out),
                seconds(time.key).trim_start()
            )
        };
        writeln!(f, "  slowest assets, key and cook, on their threads (waits included):")?;
        for index in assets.into_iter().take(count) {
            line(f, index)?;
        }
        // Every zone's scatter set, a line a cell (M6 G1a), and every drawn water surface, a line a body (M6
        // W3a), in the report's order: placement and the water's cook are the cook's to budget one by one,
        // however few of them are among the slowest.
        let each = [
            (SCATTER_COOKER.name, "scatter sets, a line a cell"),
            (WATER_COOKER.name, "water surfaces, a line a body"),
        ];
        for (cooker, heading) in each {
            let listed: Vec<usize> = (0..timings.assets.len().min(report.assets.len()))
                .filter(|&index| timings.assets[index].cooker == cooker)
                .collect();
            if !listed.is_empty() {
                writeln!(f, "  {heading}, key and cook:")?;
                for index in listed {
                    line(f, index)?;
                }
            }
        }
        // And every river's reading (M6 H3a): what its zone's cook found along it.
        if !report.rivers.is_empty() {
            writeln!(f, "  rivers, a line a river:")?;
            for river in &report.rivers {
                writeln!(
                    f,
                    "  {} `{}`: {} stretch(es), {} fall(s), {} rapids site(s), {} fall foot site(s)",
                    relative(&river.zone, source),
                    river.name,
                    river.stretches,
                    river.falls,
                    river.rapids,
                    river.feet
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use sapphire_assets::AssetId;

    use super::*;
    use crate::cache::{CacheKey, Hashed, Stage};
    use crate::cook::CookedAsset;

    fn millis(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// A report of four assets with times fixed, as a cook under `/content` into `/loose` would make it.
    fn fixed_report() -> CookReport {
        let asset = |n: u8, source: &str, output: &str, status| CookedAsset {
            id: AssetId::from_bytes([n; 16]),
            source: PathBuf::from("/content").join(source),
            output: PathBuf::from("/loose").join(output),
            key: CacheKey::reach(&blake3::hash(&[n]), Stage { name: "test", version: 1 }),
            output_hash: blake3::hash(&[n]),
            status,
            name: String::new(),
            texture: None,
            ships_with: Vec::new(),
            warning: None,
            note: None,
        };
        let time = |importer, cooker, key, cook| AssetTime {
            importer,
            cooker,
            key: millis(key),
            cook: millis(cook),
        };
        CookReport {
            assets: vec![
                asset(1, "hero/hero.vrm", "hero/hero.smesh", CookStatus::Cooked),
                asset(2, "hero/albedo.png", "hero/albedo.ktx2", CookStatus::Cooked),
                asset(3, "hero/normal.png", "hero/normal.ktx2", CookStatus::Cached),
                asset(4, "hero/hero.material.ron", "hero/hero.smat", CookStatus::UpToDate),
            ],
            timings: CookTimings {
                phases: vec![
                    (Phase::Plan, millis(120)),
                    (Phase::Independent, millis(2_500)),
                    (Phase::Dependent, millis(30)),
                    (Phase::Pack, millis(1_250)),
                ],
                assets: vec![
                    time("vrm", "smesh", 15, 1_985),
                    time("image", "ktx2 (ktx2 0.5.0, ctt 0.6.1)", 5, 700),
                    time("image", "ktx2 (ktx2 0.5.0, ctt 0.6.1)", 5, 2),
                    time("material", "smat", 1, 1),
                ],
            },
            ..CookReport::default()
        }
    }

    #[test]
    fn the_report_prints_the_phases_and_the_slowest_stages_and_assets() {
        let mut report = fixed_report();
        report.hashing.sources = Hashed { by_stat: 1, files: 3, bytes: 3 << 19, time: millis(40) };
        report.hashing.outputs.by_stat = 4;
        let slowest = Slowest {
            report: &report,
            cook: Cook::Desktop,
            source: Path::new("/content"),
            out: Path::new("/loose"),
            count: 2,
        };
        let expected = "\
desktop: 3.900 s in all, 4 asset(s)
  phases, wall time:
     0.120 s  plan
     2.500 s  cook what reads nothing cooked
     0.030 s  move sets, materials, probes, navmeshes, zones
     1.250 s  pack
  content cache: 2 cooked (missed), 1 from the store, 1 up to date; 0 hit(s) recooked to check
  files keys read, hashed or known by their stat, time on threads:
     0.040 s  sources: 3 hashed (1.5 MiB), 1 lookup(s) by stat
     0.000 s  outputs: 0 hashed (0.0 MiB), 4 lookup(s) by stat
  slowest stages, their assets' time on threads:
     2.000 s  vrm -> smesh (1 asset(s))
     0.712 s  image -> ktx2 (2 asset(s))
  slowest assets, key and cook, on their threads (waits included):
     2.000 s  hero/hero.vrm -> hero/hero.smesh (cooked; key 0.015 s)
     0.705 s  hero/albedo.png -> hero/albedo.ktx2 (cooked; key 0.005 s)
";
        assert_eq!(slowest.to_string(), expected);

        // Every stage and asset when there's room, ties in the report's order.
        let all = Slowest { count: 10, ..slowest };
        let text = all.to_string();
        let stages = text.split("slowest stages").nth(1).unwrap();
        assert!(stages.contains("material -> smat (1 asset(s))"));
        let assets: Vec<&str> = text
            .split("slowest assets, key and cook, on their threads (waits included):\n")
            .nth(1)
            .unwrap()
            .lines()
            .collect();
        assert_eq!(assets.len(), 4);
        assert!(assets[2].ends_with("hero/normal.png -> hero/normal.ktx2 (from cache; key 0.005 s)"));
        assert!(assets[3].ends_with("(up to date; key 0.001 s)"));
    }

    #[test]
    fn every_scatter_set_has_a_line_of_its_own() {
        let mut report = fixed_report();
        for (n, cell) in [(5, "0.0"), (6, "0.1")] {
            report.assets.push(CookedAsset {
                id: AssetId::from_bytes([n; 16]),
                source: PathBuf::from("/content/wood/grove.zone.ron"),
                output: PathBuf::from(format!("/loose/wood/grove.scatter.{cell}.sscatter")),
                key: CacheKey::reach(&blake3::hash(&[n]), Stage { name: "test", version: 1 }),
                output_hash: blake3::hash(&[n]),
                status: CookStatus::Cooked,
                name: String::new(),
                texture: None,
                ships_with: Vec::new(),
                warning: None,
                note: None,
            });
            report.timings.assets.push(AssetTime {
                importer: "foliage document",
                cooker: SCATTER_COOKER.name,
                key: millis(1),
                cook: millis(u64::from(n)),
            });
        }
        let slowest = Slowest {
            report: &report,
            cook: Cook::Desktop,
            source: Path::new("/content"),
            out: Path::new("/loose"),
            count: 2,
        };
        let text = slowest.to_string();
        let cells: Vec<&str> = text
            .split("scatter sets, a line a cell, key and cook:\n")
            .nth(1)
            .expect("listed")
            .lines()
            .collect();
        assert_eq!(
            cells,
            [
                "     0.006 s  wood/grove.zone.ron -> wood/grove.scatter.0.0.sscatter (cooked; key 0.001 s)",
                "     0.007 s  wood/grove.zone.ron -> wood/grove.scatter.0.1.sscatter (cooked; key 0.001 s)",
            ]
        );
        assert!(!fixed_report_text().contains("scatter sets"), "a cook with none says nothing of them");
    }

    #[test]
    fn every_water_surface_has_a_line_of_its_own() {
        let mut report = fixed_report();
        report.assets.push(CookedAsset {
            id: AssetId::from_bytes([7; 16]),
            source: PathBuf::from("/content/wood/grove.zone.ron"),
            output: PathBuf::from("/loose/wood/grove.water.00000000000000aa.swater"),
            key: CacheKey::reach(&blake3::hash(&[7]), Stage { name: "test", version: 1 }),
            output_hash: blake3::hash(&[7]),
            status: CookStatus::Cooked,
            name: String::new(),
            texture: None,
            ships_with: Vec::new(),
            warning: None,
            note: None,
        });
        report.timings.assets.push(AssetTime {
            importer: "zone",
            cooker: WATER_COOKER.name,
            key: millis(1),
            cook: millis(3),
        });
        let slowest = Slowest {
            report: &report,
            cook: Cook::Desktop,
            source: Path::new("/content"),
            out: Path::new("/loose"),
            count: 2,
        };
        let text = slowest.to_string();
        let bodies: Vec<&str> = text
            .split("water surfaces, a line a body, key and cook:\n")
            .nth(1)
            .expect("listed")
            .lines()
            .collect();
        assert_eq!(
            bodies,
            [
                "     0.004 s  wood/grove.zone.ron -> wood/grove.water.00000000000000aa.swater (cooked; key 0.001 s)"
            ]
        );
        assert!(!fixed_report_text().contains("water surfaces"), "a cook with none says nothing of them");
    }

    #[test]
    fn every_river_has_a_line_of_its_own() {
        let mut report = fixed_report();
        report.rivers.push(crate::zone::river::RiverLine {
            zone: PathBuf::from("/content/wood/grove.zone.ron"),
            name: "race".to_owned(),
            stretches: 4,
            falls: 1,
            rapids: 3,
            feet: 1,
        });
        let slowest = Slowest {
            report: &report,
            cook: Cook::Desktop,
            source: Path::new("/content"),
            out: Path::new("/loose"),
            count: 2,
        };
        let text = slowest.to_string();
        let rivers: Vec<&str> =
            text.split("rivers, a line a river:\n").nth(1).expect("listed").lines().collect();
        assert_eq!(
            rivers,
            ["  wood/grove.zone.ron `race`: 4 stretch(es), 1 fall(s), 3 rapids site(s), 1 fall foot site(s)"]
        );
        assert!(!fixed_report_text().contains("rivers"), "a cook with none says nothing of them");
    }

    fn fixed_report_text() -> String {
        let report = fixed_report();
        Slowest {
            report: &report,
            cook: Cook::Desktop,
            source: Path::new("/"),
            out: Path::new("/"),
            count: 2,
        }
        .to_string()
    }

    #[test]
    fn an_assets_clock_adds_each_steps_time() {
        let clocks = AssetClocks::new(2);
        let busy = |ms| std::thread::sleep(millis(ms));
        assert_eq!(clocks.time(1, Step::Key, || 7), 7, "the work's own result");
        clocks.time(1, Step::Cook, || busy(2));
        clocks.time(1, Step::Cook, || busy(2));
        let (key, cook) = clocks.read(1);
        assert!(key < cook && cook >= millis(4), "{key:?} {cook:?}");
        assert_eq!(clocks.read(0), (Duration::ZERO, Duration::ZERO), "another asset's is its own");

        let mut timings = CookTimings::default();
        let mut watch = Stopwatch::start();
        busy(1);
        timings.ended(Phase::Plan, &mut watch);
        timings.ended(Phase::Pack, &mut watch);
        let [(Phase::Plan, plan), (Phase::Pack, pack)] = timings.phases[..] else { panic!("{timings:?}") };
        assert!(plan >= millis(1), "{plan:?}");
        assert_eq!(timings.total(), plan + pack);
    }
}
