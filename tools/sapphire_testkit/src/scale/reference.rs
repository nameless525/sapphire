//! The report's reference (M6 B10): `bench/reference.ron`, which says what a timed line set on the MacBook is
//! judged at on the Mac Studio (docs/m6-plan.md §1, "Judged on the Mac Studio"; spec §3.11).
//!
//! A line L on row R at percentile q of a unit is judged at L × R<sub>S</sub> / R<sub>M</sub>: R's q on the unit at
//! an anchor commit, on the Mac Studio and on the MacBook, each the median of its valid rounds. The document holds
//! those figures, the MacBook's with the tracked record each comes from and the Mac Studio's once B0 has measured
//! them, and how a row without a figure of its own finds one:
//!
//! 1. **Its own:** the first anchor, in the document's order, holding a figure for the unit's run, arm, tier, row
//!    and percentile.
//! 2. **A class ratio:** a class of rows on the tier whose saving B0's validation pairs showed scaling off the
//!    frame's factor, measured as a pair on both machines.
//! 3. **The frame's:** the unit's own `gpu frame` for a GPU pass row, `cpu frame` for a CPU row.
//! 4. **Borrowed:** a unit the MacBook never ran takes a named unit's factor, by the same steps. Where that unit
//!    has the MacBook's figure for the row but no Mac Studio one (every round void here), the borrower takes,
//!    on that tier, the first of the lender's `fallback` units that has one, marked as such (M6 B0): a weaker
//!    reading, since the fallback draws another place.
//!
//! A figure the Mac Studio hasn't read yet is a factor not measured, and judges nothing; a row with none at all
//! has no factor. Figures are milliseconds, as the plan and the spec write them.

use std::collections::BTreeSet;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use serde::Deserialize;

/// The reference's place, relative to the workspace root.
pub const REFERENCE: &str = "bench/reference.ron";

/// The reference as written.
#[derive(Debug, Deserialize, TypePath)]
#[type_path = "sapphire::testkit"]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// The anchor commits, preferred first: a row's figure comes from the first that holds it (4cf2a9c84, then
    /// f4efa213e, by the plan's rule).
    pub anchors: Vec<Anchor>,
    /// Rows whose savings scale off the frame's factor, each with a pair's saving on both machines.
    #[serde(default)]
    pub classes: Vec<Class>,
    /// Units the MacBook never ran, each with the unit whose factor it takes.
    #[serde(default)]
    pub borrowed: Vec<Borrowed>,
    /// Lenders with units to take in their place, in order, on a tier where the lender has no Mac Studio figure.
    #[serde(default)]
    pub fallback: Vec<Fallback>,
}

impl Versioned for Reference {
    /// 1: M6 B10.
    const VERSION: u32 = 1;
}

/// One anchor commit and what was read at it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    /// The commit both machines measured, as a batch's folder names it (`target/bench-scale/<commit>/`).
    pub commit: String,
    /// What the commit is, in the report's words.
    pub about: String,
    pub figures: Vec<Figure>,
}

/// A unit's row at one percentile, on both machines.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Figure {
    /// The manifest's run, and its arm for a pair's variant.
    pub run: String,
    #[serde(default)]
    pub arm: Option<String>,
    pub tier: String,
    /// The bench's row, `gpu frame` or `secondary motion`, as its log names it.
    pub row: String,
    pub at: Percentile,
    /// The MacBook's reading, in ms: the median of its valid rounds.
    pub macbook: f64,
    /// Where the MacBook's reading is recorded: the plan, the spec, the runbook, or the MacBook's logs at a commit.
    pub source: String,
    /// The Mac Studio's reading, in ms, the same way: none until B0 has measured it.
    #[serde(default)]
    pub studio: Option<f64>,
}

/// Which of a row's statistics a figure is.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum Percentile {
    P50,
    P95,
    /// The worst frame, which exit test 4 reads the CPU's tails at.
    Worst,
}

impl Percentile {
    pub fn name(self) -> &'static str {
        match self {
            Self::P50 => "p50",
            Self::P95 => "p95",
            Self::Worst => "worst",
        }
    }
}

/// A class of rows that takes its own ratio on a tier (fixed per-pass costs, per-pixel work, bandwidth), from a
/// validation pair's saving measured on both machines.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Class {
    pub name: String,
    pub tier: String,
    /// The rows it takes, as the bench's log names them.
    pub rows: Vec<String>,
    /// The pair's saving on the MacBook, in ms, and where it is recorded.
    pub macbook: f64,
    pub source: String,
    /// The same pair's saving on the Mac Studio: none until B0 has measured it.
    #[serde(default)]
    pub studio: Option<f64>,
}

/// A unit the MacBook never ran, and the unit whose factor it takes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Borrowed {
    pub run: String,
    /// The tiers it borrows on: every tier if none.
    #[serde(default)]
    pub tiers: Vec<String>,
    /// The run it takes its factor from, on the same tier unless `from_tier` names one.
    pub from: String,
    #[serde(default)]
    pub from_tier: Option<String>,
    /// Why that unit is the nearest, in the report's words.
    pub why: String,
}

/// What a lender's borrowers take, in order, where the lender has no Mac Studio figure for a row (M6 B0).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fallback {
    /// The lender.
    pub run: String,
    /// The units to try in its place, first first: the same zone's measured unit, then the district's walk.
    pub then: Vec<String>,
    /// Why each is near enough, and how much weaker, in the report's words.
    pub why: String,
}

/// A factor found for a row, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Factor<'a> {
    pub how: How<'a>,
    /// The anchor's commit the figures were read at; none for a class's, which a pair's saving gives.
    pub at: Option<&'a str>,
    pub macbook: f64,
    pub studio: Option<f64>,
}

/// Where a row's factor came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum How<'a> {
    Own,
    /// The unit's frame row's (`gpu frame` or `cpu frame`).
    Frame(&'static str),
    Class(&'a str),
    /// Another unit's, by its run (on another tier where the borrowing names one), and how that one found it.
    Borrowed {
        from: &'a str,
        tier: Option<&'a str>,
        how: Box<How<'a>>,
    },
    /// A fallback's: the lender (`instead_of`) had no Mac Studio figure for the row, so `from`, the first of its
    /// fallback units with one, lent instead.
    Fallback {
        from: &'a str,
        instead_of: &'a str,
        how: Box<How<'a>>,
    },
}

impl Factor<'_> {
    /// The Mac Studio's reading over the MacBook's: what a line in ms is multiplied by. `None` until measured.
    pub fn value(&self) -> Option<f64> {
        Some(self.studio? / self.macbook)
    }
}

/// What a row is, for its factor: a unit (a run on a tier, an arm of a pair), a row and a percentile.
#[derive(Clone, Copy, Debug)]
pub struct Key<'k> {
    pub run: &'k str,
    pub arm: Option<&'k str>,
    pub tier: &'k str,
    pub row: &'k str,
    pub at: Percentile,
}

impl Reference {
    /// Reads and checks a reference: a malformed one is an error, never a panic.
    pub fn parse(text: &str) -> Result<Self, String> {
        let reference: Self = sapphire_serialize::from_ron(text).map_err(|error| error.to_string())?;
        reference.check()?;
        Ok(reference)
    }

    fn check(&self) -> Result<(), String> {
        let reading = |what: &str, value: f64| {
            if value.is_finite() && value > 0.0 {
                Ok(())
            } else {
                Err(format!("{what}: a reading must be a number of ms above 0, not {value}"))
            }
        };
        if self.anchors.is_empty() {
            return Err("the reference names no anchor".into());
        }
        let mut commits = BTreeSet::new();
        let mut owned = BTreeSet::new();
        for anchor in &self.anchors {
            if anchor.commit.is_empty() || !commits.insert(anchor.commit.as_str()) {
                return Err(format!("anchor {:?} is empty or listed twice", anchor.commit));
            }
            let mut keys = BTreeSet::new();
            for figure in &anchor.figures {
                let what = format!(
                    "{} {}{} {} {} {}",
                    anchor.commit,
                    figure.run,
                    figure.arm.as_deref().map(|arm| format!(" {arm}")).unwrap_or_default(),
                    figure.tier,
                    figure.row,
                    figure.at.name()
                );
                if !keys.insert((&figure.run, &figure.arm, &figure.tier, &figure.row, figure.at)) {
                    return Err(format!("{what} is listed twice"));
                }
                if figure.source.trim().is_empty() {
                    return Err(format!("{what}: the MacBook's figure names no source"));
                }
                reading(&what, figure.macbook)?;
                if let Some(studio) = figure.studio {
                    reading(&what, studio)?;
                }
                owned.insert((figure.run.as_str(), figure.tier.as_str()));
            }
        }
        let mut assigned = BTreeSet::new();
        for class in &self.classes {
            for row in &class.rows {
                if !assigned.insert((&class.tier, row)) {
                    return Err(format!("{row} on {} is assigned to a class twice", class.tier));
                }
            }
            if class.rows.is_empty() || class.source.trim().is_empty() {
                return Err(format!("class {:?} needs its rows and its source", class.name));
            }
            reading(&format!("class {}", class.name), class.macbook)?;
            if let Some(studio) = class.studio {
                reading(&format!("class {}", class.name), studio)?;
            }
        }
        for borrowed in &self.borrowed {
            if borrowed.from == borrowed.run
                && borrowed
                    .from_tier
                    .as_ref()
                    .is_none_or(|tier| borrowed.tiers.is_empty() || borrowed.tiers.contains(tier))
            {
                return Err(format!("{} borrows from itself", borrowed.run));
            }
            let lent = owned.iter().any(|&(run, tier)| {
                run == borrowed.run && (borrowed.tiers.is_empty() || borrowed.tiers.iter().any(|t| t == tier))
            });
            if lent {
                return Err(format!(
                    "{} borrows {}'s factor on a tier it has figures of its own on",
                    borrowed.run, borrowed.from
                ));
            }
        }
        // Two borrowings of one run may split its tiers (a tier each its own lender), never share one.
        for (at, first) in self.borrowed.iter().enumerate() {
            let overlap = self.borrowed[at + 1..].iter().any(|second| {
                second.run == first.run
                    && (first.tiers.is_empty()
                        || second.tiers.is_empty()
                        || first.tiers.iter().any(|tier| second.tiers.contains(tier)))
            });
            if overlap {
                return Err(format!("{} borrows twice on one tier", first.run));
            }
        }
        for fallback in &self.fallback {
            if fallback.then.is_empty() || fallback.then.contains(&fallback.run) {
                return Err(format!("{}'s fallback needs units other than itself", fallback.run));
            }
        }
        Ok(())
    }

    /// The row's factor, by the module's order, or `None` where the MacBook has no figure the row can take.
    pub fn factor(&self, key: Key<'_>) -> Option<Factor<'_>> {
        self.find(key, 0)
    }

    fn find(&self, key: Key<'_>, depth: usize) -> Option<Factor<'_>> {
        if let Some(found) = self.own(key) {
            return Some(found);
        }
        if let Some(class) = self
            .classes
            .iter()
            .find(|class| class.tier == key.tier && class.rows.iter().any(|row| row == key.row))
        {
            return Some(Factor {
                how: How::Class(&class.name),
                at: None,
                macbook: class.macbook,
                studio: class.studio,
            });
        }
        let frame = if key.row.starts_with("gpu ") { "gpu frame" } else { "cpu frame" };
        if key.row != frame
            && let Some(found) = self.own(Key { row: frame, ..key })
        {
            return Some(Factor { how: How::Frame(frame), ..found });
        }
        // A borrowing never chains past one step, so a cycle in the document can't loop.
        if depth > 0 {
            return None;
        }
        let borrowed = self.borrowed.iter().find(|borrowed| {
            borrowed.run == key.run
                && (borrowed.tiers.is_empty() || borrowed.tiers.iter().any(|t| t == key.tier))
        })?;
        let tier = borrowed.from_tier.as_deref().unwrap_or(key.tier);
        let lender = self.find(Key { run: &borrowed.from, arm: None, tier, ..key }, depth + 1);
        if lender.as_ref().is_some_and(|lender| lender.value().is_none())
            && let Some(fallback) = self.fallback.iter().find(|fallback| fallback.run == borrowed.from)
            && let Some((from, found)) = fallback.then.iter().find_map(|then| {
                let found = self.find(Key { run: then, arm: None, tier, ..key }, depth + 1)?;
                found.value().map(|_| (then, found))
            })
        {
            let how = How::Fallback { from, instead_of: &borrowed.from, how: Box::new(found.how) };
            return Some(Factor { how, ..found });
        }
        let lender = lender?;
        let how = How::Borrowed {
            from: &borrowed.from,
            tier: borrowed.from_tier.as_deref(),
            how: Box::new(lender.how),
        };
        Some(Factor { how, ..lender })
    }

    fn own(&self, key: Key<'_>) -> Option<Factor<'_>> {
        self.anchors.iter().find_map(|anchor| {
            anchor
                .figures
                .iter()
                .find(|figure| {
                    figure.run == key.run
                        && figure.arm.as_deref() == key.arm
                        && figure.tier == key.tier
                        && figure.row == key.row
                        && figure.at == key.at
                })
                .map(|figure| Factor {
                    how: How::Own,
                    at: Some(&anchor.commit),
                    macbook: figure.macbook,
                    studio: figure.studio,
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A reference in its envelope, around `data`'s fields.
    fn document(data: &str) -> String {
        format!("(type: \"sapphire::testkit::Reference\", version: 1, data: ({data}))")
    }

    fn figure(run: &str, tier: &str, row: &str, at: &str, macbook: f64, studio: Option<f64>) -> String {
        let studio = studio.map_or_else(String::new, |studio| format!(", studio: Some({studio})"));
        format!(
            "(run: \"{run}\", tier: \"{tier}\", row: \"{row}\", at: {at}, macbook: {macbook}, source: \"a record\"{studio})"
        )
    }

    fn key<'k>(run: &'k str, tier: &'k str, row: &'k str, at: Percentile) -> Key<'k> {
        Key { run, arm: None, tier, row, at }
    }

    /// The arithmetic: the Mac Studio's reading over the MacBook's, from the first anchor that holds the row;
    /// a row with none of its own takes its class's, else its frame row's.
    #[test]
    fn a_factor_is_the_studios_reading_over_the_macbooks_from_the_first_anchor() {
        let text = document(&format!(
            "anchors: [(commit: \"new\", about: \"later\", figures: [{}]), \
             (commit: \"old\", about: \"earlier\", figures: [{}, {}])], \
             classes: [(name: \"per pixel\", tier: \"desktop-low\", rows: [\"gpu taa\"], macbook: 0.6, \
             source: \"a pair\", studio: Some(0.12))]",
            figure("fight", "desktop-low", "gpu frame", "P95", 8.0, Some(2.0)),
            figure("fight", "desktop-low", "gpu frame", "P95", 10.0, Some(3.0)),
            figure("fight", "desktop-low", "cpu frame", "P95", 2.0, None),
        ));
        let reference = Reference::parse(&text).unwrap();
        let frame = reference.factor(key("fight", "desktop-low", "gpu frame", Percentile::P95)).unwrap();
        assert_eq!((frame.how.clone(), frame.at, frame.value()), (How::Own, Some("new"), Some(0.25)));
        // A pass row with no figure of its own takes the frame's; one in a class takes the class's.
        let main = reference.factor(key("fight", "desktop-low", "gpu main", Percentile::P95)).unwrap();
        assert_eq!((main.value(), main.how), (Some(0.25), How::Frame("gpu frame")));
        let taa = reference.factor(key("fight", "desktop-low", "gpu taa", Percentile::P95)).unwrap();
        assert_eq!((taa.how.clone(), taa.at), (How::Class("per pixel"), None));
        assert!((taa.value().unwrap() - 0.2).abs() < 1e-12);
        // A CPU row takes the CPU frame's, here not measured yet: a factor, with no value.
        let springs =
            reference.factor(key("fight", "desktop-low", "secondary motion", Percentile::P95)).unwrap();
        assert_eq!((springs.value(), springs.how), (None, How::Frame("cpu frame")));
        // Another percentile, tier or run has nothing to take.
        assert!(reference.factor(key("fight", "desktop-low", "gpu frame", Percentile::Worst)).is_none());
        assert!(reference.factor(key("fight", "mobile-low", "gpu frame", Percentile::P95)).is_none());
        assert!(reference.factor(key("walk", "desktop-low", "gpu frame", Percentile::P95)).is_none());
    }

    /// A unit the MacBook never ran takes the named unit's factor on its tier (or the one named), marked as
    /// borrowed with how the lender found it, and only on the tiers it borrows on.
    #[test]
    fn a_borrowed_factor_is_the_lenders_and_says_so() {
        let text = document(&format!(
            "anchors: [(commit: \"a\", about: \"\", figures: [{}, {}, {}])], borrowed: [\
             (run: \"rain\", from: \"walk\", why: \"the walk, wet\"), \
             (run: \"fight\", tiers: [\"mobile-low\"], from: \"walk\", why: \"void there\"), \
             (run: \"wide\", from: \"walk\", from_tier: Some(\"desktop-high\"), why: \"4K on Desktop-High\")]",
            figure("walk", "mobile-low", "gpu frame", "P95", 2.0, Some(1.0)),
            figure("walk", "desktop-high", "gpu frame", "P95", 10.0, Some(4.0)),
            figure("fight", "desktop-high", "gpu frame", "P95", 10.0, Some(5.0)),
        ));
        let reference = Reference::parse(&text).unwrap();
        let rain = reference.factor(key("rain", "mobile-low", "gpu main", Percentile::P95)).unwrap();
        let lent = How::Borrowed { from: "walk", tier: None, how: Box::new(How::Frame("gpu frame")) };
        assert_eq!((rain.value(), rain.how), (Some(0.5), lent));
        let fight = reference.factor(key("fight", "mobile-low", "gpu frame", Percentile::P95)).unwrap();
        assert!(matches!(fight.how, How::Borrowed { from: "walk", .. }));
        // Where it has its own it keeps them.
        let own = reference.factor(key("fight", "desktop-high", "gpu frame", Percentile::P95)).unwrap();
        assert_eq!((own.value(), own.how), (Some(0.5), How::Own));
        let wide = reference.factor(key("wide", "desktop-low", "gpu frame", Percentile::P95)).unwrap();
        assert_eq!(wide.value(), Some(0.4));
        assert!(matches!(wide.how, How::Borrowed { tier: Some("desktop-high"), .. }));
        // A lender with nothing on the tier lends nothing.
        assert!(reference.factor(key("rain", "desktop-low", "gpu frame", Percentile::P95)).is_none());
    }

    /// Where the lender has no Mac Studio figure for the row, its borrowers take the first of its fallback units
    /// with one, marked as a fallback; with none measured either, the lender's unmeasured factor stands.
    #[test]
    fn a_lender_with_no_studio_figure_falls_back_in_order() {
        let text = document(&format!(
            "anchors: [(commit: \"a\", about: \"\", figures: [{}, {}, {}, {}, {}, {}, {}])], borrowed: [\
             (run: \"rain\", from: \"walk\", why: \"the walk, wet\"), \
             (run: \"brawl\", tiers: [\"desktop-high\"], from: \"fight\", why: \"the zone's fight\"), \
             (run: \"brawl\", tiers: [\"desktop-low\", \"mobile-low\"], from: \"walk\", why: \"the zone's walk\")], \
             fallback: [(run: \"walk\", then: [\"fight\", \"tour\"], why: \"weaker\")]",
            figure("walk", "desktop-high", "gpu frame", "P95", 10.0, None),
            figure("walk", "desktop-low", "gpu frame", "P95", 6.0, None),
            figure("fight", "desktop-high", "gpu frame", "P95", 10.0, Some(3.0)),
            figure("tour", "desktop-high", "gpu frame", "P95", 10.0, Some(2.0)),
            figure("tour", "desktop-low", "gpu frame", "P95", 8.0, Some(2.0)),
            figure("walk", "mobile-high", "gpu frame", "P95", 4.0, None),
            figure("tour", "mobile-low", "gpu frame", "P95", 2.0, Some(1.0)),
        ));
        let reference = Reference::parse(&text).unwrap();
        let factor = |run, tier| reference.factor(key(run, tier, "gpu main", Percentile::P95));
        // The zone's own measured unit first, then the district's walk.
        let high = factor("rain", "desktop-high").unwrap();
        let instead =
            |from| How::Fallback { from, instead_of: "walk", how: Box::new(How::Frame("gpu frame")) };
        assert_eq!((high.value(), high.how), (Some(0.3), instead("fight")));
        let low = factor("rain", "desktop-low").unwrap();
        assert_eq!((low.value(), low.how), (Some(0.25), instead("tour")));
        // Tiered borrowings: the fight's on Desktop-High, the walk's (falling back) on Desktop-Low.
        let brawl = factor("brawl", "desktop-high").unwrap();
        assert!(matches!(brawl.how, How::Borrowed { from: "fight", .. }), "{brawl:?}");
        assert_eq!(factor("brawl", "desktop-low").unwrap().how, instead("tour"));
        // No fallback measured on the tier: the lender's unmeasured factor stands, marked as the lender's.
        let high = factor("rain", "mobile-high").unwrap();
        assert_eq!(high.value(), None);
        assert!(matches!(high.how, How::Borrowed { from: "walk", .. }), "{high:?}");
        // A lender with no figure at all on the tier lends nothing and falls back to nothing, though a fallback
        // unit has a Mac Studio figure there: only a lender the Mac Studio hasn't read falls back.
        assert!(factor("rain", "mobile-low").is_none());
        assert!(factor("brawl", "mobile-low").is_none());
    }

    /// A reference that is wrong is an error naming what is wrong, never a panic.
    #[test]
    fn a_malformed_reference_is_refused() {
        let one = figure("fight", "desktop-low", "gpu frame", "P95", 8.0, None);
        let anchors =
            |figures: &str| format!("anchors: [(commit: \"a\", about: \"\", figures: [{figures}])]");
        let refused = |data: String, why: &str| {
            let error = Reference::parse(&document(&data)).unwrap_err();
            assert!(error.contains(why), "{why}: {error}");
        };
        refused(format!("{}, extra: 1", anchors(&one)), "extra");
        refused("anchors: []".to_owned(), "no anchor");
        refused(anchors(&format!("{one}, {one}")), "listed twice");
        refused(anchors(&figure("fight", "desktop-low", "gpu frame", "P95", 0.0, None)), "above 0");
        refused(anchors(&figure("fight", "desktop-low", "gpu frame", "P95", 8.0, Some(-1.0))), "above 0");
        refused(anchors(&one.replace("a record", " ")), "no source");
        refused(anchors(&one.replace("P95", "P90")), "P90");
        refused(
            format!("{}, borrowed: [(run: \"fight\", from: \"walk\", why: \"\")]", anchors(&one)),
            "of its own",
        );
        refused(
            format!("{}, borrowed: [(run: \"walk\", from: \"walk\", why: \"\")]", anchors(&one)),
            "from itself",
        );
        refused(
            format!(
                "{}, borrowed: [(run: \"walk\", from: \"fight\", why: \"\"), \
                 (run: \"walk\", tiers: [\"desktop-low\"], from: \"tour\", why: \"\")]",
                anchors(&one)
            ),
            "twice on one tier",
        );
        refused(
            format!("{}, fallback: [(run: \"walk\", then: [\"walk\"], why: \"\")]", anchors(&one)),
            "other than itself",
        );
        let class = r#"(name:"a", tier:"desktop-low", rows:["gpu taa"], macbook:1.0, source:"test")"#;
        let other = class.replace("1.0", "2.0");
        for pair in [format!("{class},{other}"), format!("{other},{class}")] {
            refused(format!("{}, classes: [{pair}]", anchors(&one)), "class twice");
        }
        let loan = format!(
            r#"{}, borrowed: [(run:"walk", tiers:["mobile-low"], from:"walk", from_tier:Some("mobile-low"), why:"same")]"#,
            anchors(&one)
        );
        refused(loan.clone(), "from itself");
        Reference::parse(&document(&loan.replace("Some(\"mobile-low\")", "Some(\"desktop-low\")"))).unwrap();
        let wrong_type = document(&anchors(&one)).replace("Reference", "ScaleBench");
        assert!(Reference::parse(&wrong_type).is_err());
        assert!(Reference::parse(&document(&anchors(&one)).replace("version: 1", "version: 2")).is_err());
    }

    /// The committed reference reads, prefers B9's batch, and holds exit test 2's figure.
    #[test]
    fn the_committed_reference_reads() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../").join(REFERENCE);
        let text = std::fs::read_to_string(&path).expect("the committed reference");
        let reference = Reference::parse(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        assert_eq!(reference.anchors[0].commit, "4cf2a9c84", "B9's batch is preferred");
        let figures: usize = reference.anchors.iter().map(|anchor| anchor.figures.len()).sum();
        assert_eq!(figures, 339, "289 from B10 and B0, 50 from B10b");
        // Every row's figure is the median of its valid rounds, the CPU's too: exit test 4's divisors, each its
        // tier's one valid round at f4efa213e, and the district fight's CPU frame on Desktop-High (r2; r1 void).
        let figure =
            |tier, row, at| reference.factor(key("district-fight", tier, row, at)).map(|f| f.macbook);
        assert_eq!(figure("desktop-low", "secondary motion", Percentile::Worst), Some(1.57));
        assert_eq!(figure("mobile-low", "secondary motion", Percentile::Worst), Some(1.5418));
        assert_eq!(figure("desktop-low", "texture streaming", Percentile::Worst), Some(0.815));
        assert_eq!(figure("desktop-high", "cpu frame", Percentile::P95), Some(2.9827));
        // Desktop-High's district fight at p95, the median of B9's 13 valid rounds.
        let exit_two = reference.factor(key("district-fight", "desktop-high", "gpu frame", Percentile::P95));
        assert_eq!(
            exit_two.as_ref().map(|factor| (factor.at, factor.macbook)),
            Some((Some("4cf2a9c84"), 11.36))
        );
        // B0's side: the Mac Studio's figure there, both its rounds valid, and exit test 4's restart divisor.
        let exit_two = exit_two.and_then(|factor| factor.value()).expect("B0 measured exit test 2's factor");
        assert!((0.25..0.35).contains(&exit_two), "{exit_two}");
        let restart =
            reference.factor(key("district-fight", "desktop-low", "restart", Percentile::Worst)).unwrap();
        assert_eq!((restart.at, restart.macbook, restart.studio), (Some("f4efa213e"), 7.88, Some(7.5494)));
        let shadows =
            reference.factor(key("tour-dusk", "desktop-high", "gpu shadows", Percentile::P95)).unwrap();
        assert!(matches!(shadows.how, How::Class("shadow cascades redrawn")), "{shadows:?}");
        // Nature's fight takes its own High anchors. Only the Low tiers need the walk.
        for (tier, ms, expected) in [
            ("desktop-high", 11.4, 3.4021),
            ("desktop-low", 14.0, 4.5404),
            ("mobile-high", 13.0, 4.2735),
            ("mobile-low", 26.0, 10.0716),
        ] {
            let factor = reference.factor(key("nature-fight", tier, "gpu frame", Percentile::P95)).unwrap();
            assert!((factor.value().unwrap() * ms - expected).abs() < 0.0001, "{tier}: {factor:?}");
            match tier {
                "desktop-low" | "mobile-low" => {
                    assert!(matches!(factor.how, How::Borrowed { from: "nature-walk", .. }))
                }
                _ => assert!(matches!(factor.how, How::Own)),
            }
        }
        // Every figure is a run, arm and tier of the batch's or the probes' manifest, as is every lender; a unit
        // that borrows may be one still to come.
        let manifests: Vec<_> = ["bench/scale.ron", "bench/probes.ron"]
            .map(|manifest| {
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../").join(manifest);
                crate::scale::manifest::ScaleBench::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
            })
            .into();
        let known = |run: &str, arm: Option<&str>, tier: &str| {
            manifests.iter().flat_map(|manifest| &manifest.runs).any(|known| {
                known.name == run
                    && known.on(tier)
                    && arm.is_none_or(|arm| known.variants.iter().any(|variant| variant.name == arm))
            })
        };
        for anchor in &reference.anchors {
            for figure in &anchor.figures {
                assert!(
                    known(&figure.run, figure.arm.as_deref(), &figure.tier),
                    "{} {figure:?}",
                    anchor.commit
                );
            }
        }
        for borrowed in &reference.borrowed {
            assert!(
                manifests.iter().flat_map(|m| &m.runs).any(|run| run.name == borrowed.from),
                "{borrowed:?}"
            );
        }
        for fallback in &reference.fallback {
            for run in std::iter::once(&fallback.run).chain(&fallback.then) {
                assert!(manifests.iter().flat_map(|m| &m.runs).any(|r| &r.name == run), "{fallback:?}");
            }
        }
        // `nature-walk` has its own figure on every tier since B0's rounds 6 to 8 (2026-12-20 and 12-22; its first
        // four locked here), so a nature probe borrows it rather than falling back to `nature-fight`'s.
        let rain =
            reference.factor(key("nature-rain", "desktop-high", "gpu frame", Percentile::P95)).unwrap();
        let lent = How::Borrowed { from: "nature-walk", tier: None, how: Box::new(How::Own) };
        assert_eq!((&rain.how, rain.macbook, rain.studio), (&lent, 11.0736, Some(3.1221)), "{rain:?}");
        // M6 B10b: every day probe's arm on the desktops has its CPU frame, and the overlapped fight its rows on
        // every tier, so no budgeted row of theirs reads "no factor".
        let arm = |run, arm, tier, row, at| {
            reference
                .factor(Key { run, arm: Some(arm), tier, row, at })
                .map(|factor| (factor.how, factor.macbook))
        };
        for run in ["tour-day-probes", "district-fight-day-probes"] {
            for probe in ["both", "no-grid", "no-reflections", "neither"] {
                for tier in ["desktop-high", "desktop-low"] {
                    let (how, _) = arm(run, probe, tier, "secondary motion", Percentile::P95).unwrap();
                    assert_eq!(how, How::Frame("cpu frame"), "{run} {probe} {tier}");
                }
            }
        }
        for tier in ["desktop-high", "desktop-low", "mobile-high", "mobile-low"] {
            for row in ["gpu frame", "cpu frame"] {
                assert!(
                    arm("fight-overlap", "overlaps", tier, row, Percentile::P95).is_some(),
                    "{tier} {row}"
                );
                assert!(arm("fight-overlap", "waits", tier, row, Percentile::P95).is_some(), "{tier} {row}");
            }
        }
        // Its overlapped Desktop-High rows are the median of two rounds under the 0.10 lock (13.2224, 13.2261).
        assert_eq!(
            arm("fight-overlap", "overlaps", "desktop-high", "gpu frame", Percentile::P95),
            Some((How::Own, 13.2243))
        );
        // The three units read by B0's rule, where the old one left them no figure: Desktop-Low's `neither`
        // (r1), Mobile-Low's `waits` (r1 and r2) and Desktop-High's `party-kinds` at f4efa213e (r2, r1 void).
        assert_eq!(
            arm("district-fight-day-probes", "neither", "desktop-low", "gpu frame", Percentile::P95),
            Some((How::Own, 7.3538))
        );
        assert_eq!(
            arm("fight-overlap", "waits", "mobile-low", "gpu frame", Percentile::P95),
            Some((How::Own, 4.8344))
        );
        let party =
            reference.factor(key("party-kinds", "desktop-high", "gpu frame", Percentile::P95)).unwrap();
        assert_eq!((party.at, party.macbook), (Some("f4efa213e"), 9.9676));
    }
}
