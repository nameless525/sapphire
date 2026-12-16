//! What a set's parts take (M6 T12d): each part of [`Document::set_literal`](crate::Document::set_literal) and of
//! the zone's edit around it ([`crate::zone::edit_with_colliders_from`]) timed as it runs, and added up on the
//! thread that ran it, so an editor reads the share of a drag frame each part took as the difference of two
//! readings, as it reads [`crate::walk::key_steps`].
//!
//! The times are the OS clock's, through [`Stopwatch`], and say nothing a test can hold to under load: they're for
//! a sitting's report, which names the part a frame's time went to.

use std::cell::Cell;
use std::time::Duration;

use sapphire_time::Stopwatch;

/// A part of a set, as [`SetSpans`] times it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Finding the entry a path names: its keyed steps, and the guard's look at its owner.
    Looks,
    /// The value copied, for the set to change the copy.
    Clone,
    /// The new text made: the literal spliced in.
    Splice,
    /// The new text read by the document's parser.
    Parse,
    /// The new text scanned for where its values are.
    Scan,
    /// The scan held to the parse, value by value ([`crate::walk::agreement`]).
    Agree,
    /// The parse compared with the value the set was to make.
    Compare,
    /// The set put in place: the value, the text and the tree's spans as the set leaves them (an edit in place).
    InPlace,
    /// The value set in place held to its schema's rules ([`crate::Schema::in_place`]).
    Rules,
    /// The set landed: the text and the history.
    Land,
    /// A zone's edit's passes over its IDs, claims and placements, before and after the edit.
    Ids,
    /// What the set's edit marks to take back if it fails: where each document in the gesture stands in its log of
    /// changes, which copies no text.
    Marks,
}

impl Part {
    /// Every part, in [`SetSpans::parts`]' order.
    pub const ALL: [Self; 12] = [
        Self::Looks,
        Self::Clone,
        Self::Splice,
        Self::Parse,
        Self::Scan,
        Self::Agree,
        Self::Compare,
        Self::InPlace,
        Self::Rules,
        Self::Land,
        Self::Ids,
        Self::Marks,
    ];

    /// What a report calls it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Looks => "looks",
            Self::Clone => "clone",
            Self::Splice => "splice",
            Self::Parse => "parse",
            Self::Scan => "scan",
            Self::Agree => "agree",
            Self::Compare => "compare",
            Self::InPlace => "in_place",
            Self::Rules => "rules",
            Self::Land => "land",
            Self::Ids => "ids",
            Self::Marks => "marks",
        }
    }
}

/// What each part of the sets on this thread has taken since it started, and how many sets ran whole and in place.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SetSpans {
    /// Each part's time, in [`Part::ALL`]'s order.
    pub parts: [Duration; Part::ALL.len()],
    /// Sets that read the whole text again.
    pub whole: u64,
    /// Sets made in place.
    pub in_place: u64,
}

impl SetSpans {
    /// What was taken between `earlier` and this.
    #[must_use]
    pub fn since(self, earlier: Self) -> Self {
        Self {
            parts: std::array::from_fn(|at| self.parts[at].saturating_sub(earlier.parts[at])),
            whole: self.whole - earlier.whole,
            in_place: self.in_place - earlier.in_place,
        }
    }

    /// Each part's time, by name.
    #[must_use]
    pub fn parts(&self) -> [(&'static str, Duration); Part::ALL.len()] {
        std::array::from_fn(|at| (Part::ALL[at].name(), self.parts[at]))
    }

    /// One part's time.
    #[must_use]
    pub const fn of(&self, part: Part) -> Duration {
        self.parts[part as usize]
    }
}

thread_local! {
    static SPANS: Cell<SetSpans> = Cell::new(SetSpans::default());
}

/// What the sets on this thread have taken since it started: a frame's share is the difference of two.
#[must_use]
pub fn set_spans() -> SetSpans {
    SPANS.with(Cell::get)
}

/// Runs `work`, its time added to `part`'s.
pub(crate) fn timed<R>(part: Part, work: impl FnOnce() -> R) -> R {
    let watch = Stopwatch::start();
    let result = work();
    let took = watch.elapsed();
    SPANS.with(|spans| {
        let mut now = spans.get();
        now.parts[part as usize] += took;
        spans.set(now);
    });
    result
}

/// Counts a set, made in place or by reading the whole text.
pub(crate) fn count_set(in_place: bool) {
    SPANS.with(|spans| {
        let mut now = spans.get();
        if in_place {
            now.in_place += 1;
        } else {
            now.whole += 1;
        }
        spans.set(now);
    });
}
