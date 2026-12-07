//! What the editor's own work takes (M6 T12, R9): a pass of the interface, a pick, a drag's frame, an open and a
//! save's way to the pixel, each timed as it happens and kept as samples a test or a stats line reads, and what each
//! pass and drag frame did, counted ([`Work`]), which says why a time is what it is at a district's scale.
//!
//! - [`PASS_MS`]: one [`Editor::ui`](crate::app::Editor::ui) at rest (no command, drag frame, open or cook waited
//!   on in it), the frame's own work; a stage's draw is the viewport's, after the pass, and isn't in it.
//!   [`PASS_ALL_MS`] is every pass, busy ones too.
//! - [`PICK_US`]: a [`PickInZone`](crate::commands::Command::PickInZone) or a
//!   [`SelectInBox`](crate::commands::Command::SelectInBox), end to end, the index made first if it's stale.
//! - [`EDIT_FRAME_MS`]: a drag's frame, from its [`DragTo`](crate::commands::Command::DragTo) to the end of the
//!   next pass, which draws it.
//! - [`OPEN_MS`]: an open, from the document's read to the end of the first pass after it with the zone's objects
//!   made; a stage stood for it is the viewport's, and isn't in it.
//! - [`SAVE_TO_PIXEL_MS`]: a save that cooks, from the save to the end of the first pass after its cook landed.
//!
//! Journal writes a step are the journal's own counters: `editor.journal_writes` whole, and `editor.journal_changes`
//! appended (M6 T12f).
//!
//! The times are the OS clock's, through [`Stopwatch`], and say nothing a test can hold to under load; the counts
//! are exact, and a test holds those.

use std::collections::VecDeque;
use std::fmt::Write as _;

use sapphire_time::Stopwatch;

/// One pass of the interface, in milliseconds (its last, as a counter).
pub const PASS_MS: &str = "editor.pass_ms";
/// Every pass of the interface, at rest or not, in milliseconds.
pub const PASS_ALL_MS: &str = "editor.pass_all_ms";
/// A pick or a box select, in microseconds.
pub const PICK_US: &str = "editor.pick_us";
/// A drag's frame, from its command to the pass that draws it, in milliseconds.
pub const EDIT_FRAME_MS: &str = "editor.edit_frame_ms";
/// An open, from the read to the first pass after it, in milliseconds.
pub const OPEN_MS: &str = "editor.open_ms";
/// A save, to the first pass after the cook it asked for landed, in milliseconds.
pub const SAVE_TO_PIXEL_MS: &str = "editor.save_to_pixel_ms";
/// A viewport's stage stood, from its read of the cook, in milliseconds: the viewport's own
/// ([`crate::viewport::StageView::stand_times`]), logged at each stand, since only a device stands one.
pub const STAND_MS: &str = "editor.stand_ms";

/// How many of a measure's samples are kept: the newest, so a window open all day keeps a bounded list.
pub const KEPT: usize = 8192;

/// The samples of one measure, in microseconds: the newest [`KEPT`], and how many were ever taken.
#[derive(Clone, Debug, Default)]
pub struct Samples {
    kept: VecDeque<u64>,
    taken: u64,
}

impl Samples {
    /// Takes one, in microseconds.
    pub fn push(&mut self, micros: u64) {
        if self.kept.len() == KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back(micros);
        self.taken += 1;
    }

    /// Takes what `watch` has run, in microseconds.
    pub fn take(&mut self, watch: &Stopwatch) {
        self.push(u64::try_from(watch.elapsed().as_micros()).unwrap_or(u64::MAX));
    }

    /// How many were ever taken.
    #[must_use]
    pub const fn taken(&self) -> u64 {
        self.taken
    }

    /// The newest, in microseconds.
    #[must_use]
    pub fn last(&self) -> Option<u64> {
        self.kept.back().copied()
    }

    /// The median, the 95th percentile and the worst of those kept, by rank (the nearest rank, never between two),
    /// in microseconds.
    #[must_use]
    pub fn summary(&self) -> Option<Summary> {
        let mut sorted: Vec<u64> = self.kept.iter().copied().collect();
        sorted.sort_unstable();
        let rank = |share: f64| {
            let at = ((share * sorted.len() as f64).ceil() as usize).clamp(1, sorted.len());
            sorted[at - 1]
        };
        let worst = *sorted.last()?;
        Some(Summary { count: sorted.len(), p50: rank(0.5), p95: rank(0.95), worst })
    }
}

/// A measure's median, 95th percentile and worst, in microseconds, over `count` samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub count: usize,
    pub p50: u64,
    pub p95: u64,
    pub worst: u64,
}

/// What the editor did, counted since it started (see the [module docs](self)): a pass's or a drag frame's share is
/// the difference of two.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// Zone objects made, each with its handles and marks ([`crate::markers::ZoneObject`]).
    pub objects_made: u64,
    /// Handles put in a pick index.
    pub handles_indexed: u64,
    /// The zone pane's rows made, the list it scrolls through.
    pub rows_made: u64,
    /// The zone pane's rows built in a pass: those that show.
    pub rows_shown: u64,
    /// The Properties pane's tree nodes made: its every property's, or a drag's object's.
    pub nodes_made: u64,
    /// Entries a keyed path's step looked at to find the one it names (`sapphire_document::walk::key_steps`).
    pub key_steps: u64,
    /// Files the audio pane read.
    pub files_read: u64,
}

impl Work {
    /// What was done between `earlier` and this.
    #[must_use]
    pub const fn since(self, earlier: Self) -> Self {
        Self {
            objects_made: self.objects_made - earlier.objects_made,
            handles_indexed: self.handles_indexed - earlier.handles_indexed,
            rows_made: self.rows_made - earlier.rows_made,
            rows_shown: self.rows_shown - earlier.rows_shown,
            nodes_made: self.nodes_made - earlier.nodes_made,
            key_steps: self.key_steps - earlier.key_steps,
            files_read: self.files_read - earlier.files_read,
        }
    }

    /// Each count the larger of the two.
    #[must_use]
    pub fn most(self, other: Self) -> Self {
        Self {
            objects_made: self.objects_made.max(other.objects_made),
            handles_indexed: self.handles_indexed.max(other.handles_indexed),
            rows_made: self.rows_made.max(other.rows_made),
            rows_shown: self.rows_shown.max(other.rows_shown),
            nodes_made: self.nodes_made.max(other.nodes_made),
            key_steps: self.key_steps.max(other.key_steps),
            files_read: self.files_read.max(other.files_read),
        }
    }

    /// Each count by name, as a stats line prints them.
    #[must_use]
    pub const fn counts(&self) -> [(&'static str, u64); 7] {
        [
            ("objects_made", self.objects_made),
            ("handles_indexed", self.handles_indexed),
            ("rows_made", self.rows_made),
            ("rows_shown", self.rows_shown),
            ("nodes_made", self.nodes_made),
            ("key_steps", self.key_steps),
            ("files_read", self.files_read),
        ]
    }
}

/// The work of a kind of frame: how many there were, and the most any one did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    pub frames: u64,
    pub most: Work,
}

impl Tally {
    fn add(&mut self, work: Work) {
        self.frames += 1;
        self.most = self.most.most(work);
    }
}

/// Every measure's samples, and the work of passes at rest and of drag frames (see the [module docs](self)).
#[derive(Clone, Debug, Default)]
pub struct Timings {
    /// Passes at rest: the ones [`Self::at_rest`] counts.
    pub pass: Samples,
    /// Every pass.
    pub pass_all: Samples,
    pub pick: Samples,
    pub edit_frame: Samples,
    pub open: Samples,
    pub save_to_pixel: Samples,
    /// Passes with no edit in them, and no open or cook to wait on.
    pub at_rest: Tally,
    /// Drag frames, each its command and the pass after.
    pub drag_frames: Tally,
}

impl Timings {
    /// Counts a pass that did `work`: at rest unless `edit` (a drag's frame, its command's work in `work` too).
    pub(crate) fn passed(&mut self, work: Work, edit: bool) {
        if edit { self.drag_frames.add(work) } else { self.at_rest.add(work) }
    }

    /// The counters by name (R9): each measure's newest, in its own unit.
    #[must_use]
    pub fn counters(&self) -> [(&'static str, u64); 6] {
        let ms = |samples: &Samples| samples.last().map_or(0, |micros| micros / 1000);
        [
            (PASS_MS, ms(&self.pass)),
            (PASS_ALL_MS, ms(&self.pass_all)),
            (PICK_US, self.pick.last().unwrap_or(0)),
            (EDIT_FRAME_MS, ms(&self.edit_frame)),
            (OPEN_MS, ms(&self.open)),
            (SAVE_TO_PIXEL_MS, ms(&self.save_to_pixel)),
        ]
    }

    /// A stats line a measure: its median, 95th percentile and worst, then the most a pass at rest and a drag frame
    /// did of each count.
    #[must_use]
    pub fn report(&self) -> String {
        let mut text = String::new();
        let measures = [
            (PASS_MS, &self.pass, 1000.0),
            (PASS_ALL_MS, &self.pass_all, 1000.0),
            (PICK_US, &self.pick, 1.0),
            (EDIT_FRAME_MS, &self.edit_frame, 1000.0),
            (OPEN_MS, &self.open, 1000.0),
            (SAVE_TO_PIXEL_MS, &self.save_to_pixel, 1000.0),
        ];
        for (name, samples, per) in measures {
            let Some(summary) = samples.summary() else {
                let _ = writeln!(text, "{name}: none taken");
                continue;
            };
            let unit = |micros: u64| micros as f64 / per;
            let _ = writeln!(
                text,
                "{name}: p50 {:.3} p95 {:.3} worst {:.3} over {}",
                unit(summary.p50),
                unit(summary.p95),
                unit(summary.worst),
                summary.count
            );
        }
        for (what, tally) in [("a pass at rest", &self.at_rest), ("a drag frame", &self.drag_frames)] {
            let counts: Vec<String> =
                tally.most.counts().iter().map(|(name, count)| format!("{name} {count}")).collect();
            let _ = writeln!(text, "the most {what} did, over {}: {}", tally.frames, counts.join(", "));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_is_by_rank_and_keeps_only_the_newest() {
        let mut samples = Samples::default();
        assert_eq!(samples.summary(), None);
        for micros in 1..=100 {
            samples.push(micros);
        }
        assert_eq!(samples.summary(), Some(Summary { count: 100, p50: 50, p95: 95, worst: 100 }));
        for _ in 0..KEPT {
            samples.push(7);
        }
        assert_eq!(samples.taken(), 100 + KEPT as u64);
        assert_eq!(samples.summary(), Some(Summary { count: KEPT, p50: 7, p95: 7, worst: 7 }));
    }

    #[test]
    fn work_is_told_apart_by_frame() {
        let mut timings = Timings::default();
        let work = |objects_made| Work { objects_made, ..Work::default() };
        timings.passed(work(0), false);
        timings.passed(work(3), true);
        timings.passed(work(1), true);
        assert_eq!(timings.at_rest, Tally { frames: 1, most: work(0) });
        assert_eq!(timings.drag_frames, Tally { frames: 2, most: work(3) });
        assert_eq!(work(5).since(work(2)), work(3));
        assert!(timings.report().contains("editor.pass_ms: none taken"));
    }
}
