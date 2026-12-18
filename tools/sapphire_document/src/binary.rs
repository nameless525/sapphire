//! A binary document (M6 T13a): one file's bytes, held whole, a layout its kind supplies, and every edit a write
//! of bytes at an offset. It's the editor's seam for large binary sources: terrain's tiles, which W14's edits
//! write and T13b's brushes stroke, and the foliage strokes over them (G7).
//!
//! **An edit is plain data:** an offset and the bytes to put there. A region of a tile is a set of such runs once
//! its kind has mapped it (a tile's channels are planar and row-major, so a brush's disc is one run a row a
//! channel), and what a 2D region means, and which runs it comes to, is the kind's, not this module's. An edit a
//! runtime crate makes, which can't name this crate, comes here as offsets and bytes.
//!
//! **The layout** ([`Layout`]) is the kind's too. It checks the whole bytes on opening, on taking a file's new
//! bytes and before a save, so a file that isn't one of its kind never opens or saves; and it says which bytes a
//! write may touch, never the header. A write it refuses changes nothing.
//!
//! **A stroke is one step.** Writes between [`BinaryDocument::begin_gesture`] and
//! [`BinaryDocument::end_gesture`] are one step of undo, which holds for each run of bytes they touched the bytes
//! as the stroke found them, taken at its first touch only, and the bytes it left there, for redo. The runs are
//! sorted and disjoint, merged as they meet or touch, so a brush passing the same place a hundred times holds it
//! once, and the rows of a band swept across a tile merge into one run each. A run the stroke left as it found it
//! is no part of the step, and a stroke that changed nothing is no step. A write outside a stroke is a step of its
//! own. The unit is the run, not a fixed page, because a brush touches a short stretch of each row of a channel:
//! a page would hold the whole row and its neighbours for a few bytes of it, where a run holds what changed and a
//! few words of its own.
//!
//! **History** is capped as text's is, at [`HISTORY_LIMIT`] with every step's old and new bytes counted: the oldest
//! steps go whole, the nearest undo (or with none the next redo) always stays however large, and
//! [`BinaryDocument::why_no_undo`] says what went.
//!
//! **Dirty** is the bytes against the last save or take, never the history, as for text. It's kept as a count of
//! the bytes that differ from the file's, which each write moves by what it changed, so a write compares only what
//! it writes, never the whole file.
//!
//! **Never spliced:** no text merge, no patch by path, no line endings. A file that moved on is taken whole when
//! there's nothing here to lose, and waits in conflict when there is; nothing is laid back by range on top of a
//! file that changed ([`crate::DocumentSet::rebase`] lays nothing back on a binary document), because a stroke's
//! bytes mean what they do only beside the bytes they were painted against. Git never merges one either: its
//! kind's extension is `binary` in `.gitattributes`, and the merge driver refuses one by name
//! ([`crate::merge::binary`]).

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use crate::document::{HISTORY_LIMIT, Mark, Marked, Outcome, StepId, next_revision};

/// What a binary kind's files are: how their whole bytes are checked, and which of them a write may touch.
pub trait Layout: Sync {
    /// Whether `bytes` are a whole file of this kind, in its own words if not: a header that doesn't read, a size
    /// its header doesn't give.
    fn check(&self, bytes: &[u8]) -> Result<(), String>;

    /// The bytes a write may touch, of a file [`Self::check`] passed: never its header.
    fn writable(&self, bytes: &[u8]) -> Range<usize>;

    /// Whether `new` may go at `at` of `bytes`, inside [`Self::writable`]: where a kind's values have rules of their
    /// own. Every write may, unless a kind says otherwise.
    fn check_write(&self, _bytes: &[u8], _at: usize, _new: &[u8]) -> Result<(), String> {
        Ok(())
    }
}

/// A kind of binary document: registered by a suffix, its layout and its importer, beside the text kinds
/// ([`crate::kinds`]).
#[derive(Clone, Copy)]
pub struct BinaryKind {
    /// What a person calls one, in a refusal.
    pub name: &'static str,
    /// What its files' names end with.
    pub suffix: &'static str,
    pub layout: &'static dyn Layout,
    /// The importer a cook gives a new file of this kind, as its sidecar writes it: `None` for one no cook reads
    /// ([`crate::identity`]).
    pub importer: Option<&'static str>,
}

impl std::fmt::Debug for BinaryKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinaryKind").field("name", &self.name).field("suffix", &self.suffix).finish()
    }
}

impl BinaryKind {
    /// The registered binary kind a file is, by its name.
    #[must_use]
    pub fn of(path: &Path) -> Option<&'static Self> {
        crate::kinds::binary().iter().find(|kind| kind.names(path))
    }

    /// Whether a file's name is one of this kind's.
    #[must_use]
    pub fn names(&self, path: &Path) -> bool {
        path.file_name().is_some_and(|name| {
            let bytes = name.as_encoded_bytes();
            bytes[bytes.len().saturating_sub(self.suffix.len())..]
                .eq_ignore_ascii_case(self.suffix.as_bytes())
        })
    }
}

/// A write that didn't land. The bytes are as they were.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum WriteRefused {
    #[error("a write of {len} bytes at {at} runs past the file's end at {size}")]
    PastTheEnd { at: usize, len: usize, size: usize },
    /// It touches the header, or anything else its layout keeps out of a region.
    #[error("bytes {range:?} aren't a region's: only {writable:?} may be written")]
    NotWritable { range: Range<usize>, writable: Range<usize> },
    /// Its layout refuses what it would write there: its words.
    #[error("the {kind} refuses this write: {why}")]
    Layout { kind: &'static str, why: String },
}

/// One run of bytes a step changed: what was there, and what it left.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub at: usize,
    pub old: Vec<u8>,
    pub new: Vec<u8>,
}

/// A step of a binary document's undo: one write, a stroke's writes, or a file's bytes taken.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BinaryStep {
    pub label: String,
    /// Sorted and disjoint. Only a take of a file of another size changes the length, as one run of the whole.
    pub runs: Vec<Run>,
}

/// A gap between two runs of a take shorter than this joins them: a run's own cost, so a file that changed at
/// every other byte holds one run, not thousands.
const JOIN: usize = size_of::<Run>();

impl BinaryStep {
    /// The bytes it holds, for what a history costs and what its cap counts: its old and new bytes, its label, and
    /// the structs that hold them.
    #[must_use]
    pub fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.label.len()
            + self.runs.iter().map(|run| size_of::<Run>() + run.old.len() + run.new.len()).sum::<usize>()
    }

    /// What takes `old` to `new`: the runs where they differ, or one run of the whole if their sizes do.
    fn between(label: &str, old: &[u8], new: &[u8]) -> Self {
        let runs = if old.len() == new.len() {
            let mut ranges: Vec<Range<usize>> = Vec::new();
            let mut at = 0;
            while at < old.len() {
                if old[at] == new[at] {
                    at += 1;
                    continue;
                }
                let start = at;
                while at < old.len() && old[at] != new[at] {
                    at += 1;
                }
                match ranges.last_mut() {
                    Some(last) if start - last.end < JOIN => last.end = at,
                    _ => ranges.push(start..at),
                }
            }
            ranges
                .into_iter()
                .map(|range| Run {
                    at: range.start,
                    old: old[range.clone()].to_vec(),
                    new: new[range].to_vec(),
                })
                .collect()
        } else {
            vec![Run { at: 0, old: old.to_vec(), new: new.to_vec() }]
        };
        Self { label: label.to_owned(), runs }
    }
}

/// A step as history holds it.
#[derive(Clone, Debug)]
struct Held {
    id: StepId,
    step: BinaryStep,
}

impl Held {
    fn new(step: BinaryStep) -> Self {
        Self { id: StepId::next(), step }
    }
}

/// A stroke under way.
#[derive(Clone, Debug)]
struct Stroke {
    serial: u64,
    label: String,
    /// Each run it has touched, by where it starts, with the bytes it found there: sorted, disjoint, and never
    /// touching, since runs that meet or touch are merged.
    found: BTreeMap<usize, Vec<u8>>,
}

/// What a [`Mark`] of a binary document holds: its stroke's runs, and the bytes in them then.
#[derive(Clone, Debug)]
pub(crate) struct BinaryMark {
    serial: Option<u64>,
    found: Option<BTreeMap<usize, Vec<u8>>>,
    now: Vec<(usize, Vec<u8>)>,
}

impl BinaryMark {
    /// The bytes it holds.
    pub(crate) fn bytes(&self) -> usize {
        let found: usize = self.found.iter().flatten().map(|(_, run)| run.len()).sum();
        found + self.now.iter().map(|(_, run)| run.len()).sum::<usize>()
    }
}

/// A binary document open in an editor.
pub struct BinaryDocument {
    kind: &'static BinaryKind,
    bytes: Vec<u8>,
    /// What the file held when last read, written or settled. Empty when it isn't known: a document a journal
    /// kept over a file that has moved on since.
    disk: Vec<u8>,
    /// How many bytes differ from `disk`'s, where the two are the same size.
    differ: usize,
    undo: Vec<Held>,
    redo: Vec<Held>,
    stroke: Option<Stroke>,
    history_limit: usize,
    forgotten: usize,
    /// Which bytes it holds, unique in this process, as [`crate::Document::revision`] is.
    revision: u64,
}

impl std::fmt::Debug for BinaryDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BinaryDocument")
            .field("kind", &self.kind.name)
            .field("bytes", &self.bytes.len())
            .field("dirty", &self.is_dirty())
            .field("history", &self.history())
            .finish_non_exhaustive()
    }
}

/// Last writer wins. Keep only the parts of each earlier write that no later
/// one covers, as disjoint slices without copying the tile or its touched bytes.
fn final_writes<'a>(writes: impl DoubleEndedIterator<Item = (usize, &'a [u8])>) -> BTreeMap<usize, &'a [u8]> {
    let mut kept = BTreeMap::<usize, &[u8]>::new();
    for (start, bytes) in writes.rev() {
        let end = start + bytes.len();
        let mut at = start;
        if let Some((&prior, covered)) = kept.range(..=at).next_back() {
            at = at.max(prior + covered.len());
        }
        while at < end {
            if let Some((&next, covered)) = kept.range(at..end).next() {
                let past = next + covered.len();
                if next > at {
                    kept.insert(at, &bytes[at - start..next - start]);
                }
                at = past;
            } else {
                kept.insert(at, &bytes[at - start..]);
                break;
            }
        }
    }
    kept
}

impl BinaryDocument {
    /// Opens `bytes` as a document of `kind`, if its layout says they're one.
    pub fn open(kind: &'static BinaryKind, bytes: Vec<u8>) -> Result<Self, String> {
        kind.layout.check(&bytes)?;
        Ok(Self::unchecked(kind, bytes))
    }

    fn unchecked(kind: &'static BinaryKind, bytes: Vec<u8>) -> Self {
        Self {
            kind,
            disk: bytes.clone(),
            bytes,
            differ: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            stroke: None,
            history_limit: HISTORY_LIMIT,
            forgotten: 0,
            revision: next_revision(),
        }
    }

    /// A document as a journal kept it ([`crate::journal`]): `bytes` its layout passed, over `base`, the file's
    /// bytes when its edits began, as one step undo takes back to them. `None` when the file has moved on since and
    /// those bytes are gone: then it holds no step, and its file is a conflict to settle.
    pub(crate) fn recovered(kind: &'static BinaryKind, bytes: Vec<u8>, base: Option<Vec<u8>>) -> Self {
        let mut document = Self::unchecked(kind, bytes);
        match base {
            Some(base) => {
                if base != document.bytes {
                    document.push_step(BinaryStep::between(
                        "the journal's unsaved edits",
                        &base,
                        &document.bytes,
                    ));
                }
                document.disk = base;
            }
            None => document.disk = Vec::new(),
        }
        document.recount();
        document
    }

    /// Its kind.
    #[must_use]
    pub const fn kind(&self) -> &'static BinaryKind {
        self.kind
    }

    /// The bytes, as a save would write them.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Which bytes it holds: a number taken anew by every change, as [`crate::Document::revision`] is.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the bytes differ from those of the last save or take. Nothing else counts: a stroke undone, or
    /// painted and painted back, leaves a document clean.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.differ > 0 || self.bytes.len() != self.disk.len()
    }

    /// The bytes the file held when last read, written or settled: empty if a journal kept this document over a
    /// file that has moved on since.
    #[must_use]
    pub fn disk(&self) -> &[u8] {
        &self.disk
    }

    /// Says the file now holds the bytes.
    pub fn mark_saved(&mut self) {
        self.end_gesture();
        self.disk.clone_from(&self.bytes);
        self.differ = 0;
    }

    /// The bytes a write may touch now: never the header.
    #[must_use]
    pub fn writable(&self) -> Range<usize> {
        self.kind.layout.writable(&self.bytes)
    }

    /// Writes `new` at `at`, as a step of its own, or as part of the stroke under way.
    pub fn write(&mut self, label: &str, at: usize, new: &[u8]) -> Result<Outcome, WriteRefused> {
        self.write_all(label, &[(at, new)])
    }

    /// Writes each of `writes`, an offset and its bytes, as one edit: every one lands, or none does and the bytes
    /// are as they were. Its layout sees each against the bytes as they were before any of them; a later write of a
    /// place an earlier one wrote wins. It's a step of its own, or part of the stroke under way.
    pub fn write_all<B: AsRef<[u8]>>(
        &mut self,
        label: &str,
        writes: &[(usize, B)],
    ) -> Result<Outcome, WriteRefused> {
        for (at, new) in writes {
            self.check_write(*at, new.as_ref())?;
        }
        let ranges = writes.iter().map(|(at, new)| (*at, new.as_ref()));
        Ok(if writes.windows(2).all(|pair| pair[0].0 + pair[0].1.as_ref().len() <= pair[1].0) {
            self.write_ranges(label, ranges)
        } else {
            self.write_ranges(label, final_writes(ranges).into_iter())
        })
    }

    fn write_ranges<'a>(&mut self, label: &str, writes: impl Iterator<Item = (usize, &'a [u8])>) -> Outcome {
        let own = self.stroke.is_none();
        let mut outcome = Outcome::Unchanged;
        for (at, new) in writes {
            if self.bytes[at..at + new.len()] == *new {
                continue;
            }
            if own && outcome == Outcome::Unchanged {
                self.begin_gesture(label);
            }
            self.touch(at, new);
            outcome = Outcome::Changed;
        }
        if own && outcome == Outcome::Changed {
            self.end_gesture();
        }
        outcome
    }

    fn check_write(&self, at: usize, new: &[u8]) -> Result<(), WriteRefused> {
        let size = self.bytes.len();
        let end = at.checked_add(new.len()).filter(|end| *end <= size).ok_or(WriteRefused::PastTheEnd {
            at,
            len: new.len(),
            size,
        })?;
        let writable = self.writable();
        if at < writable.start || end > writable.end {
            return Err(WriteRefused::NotWritable { range: at..end, writable });
        }
        self.kind
            .layout
            .check_write(&self.bytes, at, new)
            .map_err(|why| WriteRefused::Layout { kind: self.kind.name, why })
    }

    /// Writes `new` at `at` inside the stroke under way, which keeps what it finds there at its first touch.
    fn touch(&mut self, at: usize, new: &[u8]) {
        let end = at + new.len();
        let Some(stroke) = &mut self.stroke else { return };
        // The runs this one meets or touches: those starting at or before its end and ending at or after its start.
        // Runs never touch each other, so the first that ends before it is the last to look at.
        let meeting: Vec<usize> = stroke
            .found
            .range(..=end)
            .rev()
            .take_while(|(start, old)| *start + old.len() >= at)
            .map(|(start, _)| *start)
            .collect();
        let low = meeting.iter().copied().fold(at, usize::min);
        let high = meeting.iter().map(|start| start + stroke.found[start].len()).fold(end, usize::max);
        // What it finds is the bytes now, but where an earlier touch found them first.
        let mut found = self.bytes[low..high].to_vec();
        for start in meeting {
            let old = stroke.found.remove(&start).expect("it was just found");
            found[start - low..start - low + old.len()].copy_from_slice(&old);
        }
        stroke.found.insert(low, found);
        self.put(at, new);
    }

    /// Puts `new` over the bytes at `at`, keeping the count of what differs from the file's.
    fn put(&mut self, at: usize, new: &[u8]) {
        let end = at + new.len();
        if self.disk.len() == self.bytes.len() {
            for ((now, disk), new) in self.bytes[at..end].iter().zip(&self.disk[at..end]).zip(new) {
                self.differ -= usize::from(now != disk);
                self.differ += usize::from(new != disk);
            }
        }
        self.bytes[at..end].copy_from_slice(new);
        self.revision = next_revision();
    }

    /// Lays `into` where `out_len` bytes at `at` were: an undo's or a redo's run, which changes the length only for
    /// a take of a file of another size.
    fn lay(&mut self, at: usize, out_len: usize, into: &[u8]) {
        if out_len == into.len() {
            self.put(at, into);
        } else {
            self.bytes.splice(at..at + out_len, into.iter().copied());
            self.recount();
            self.revision = next_revision();
        }
    }

    /// Counts what differs from the file's again: once a save point or a length moved, never on a write.
    fn recount(&mut self) {
        self.differ = if self.bytes.len() == self.disk.len() {
            self.bytes.iter().zip(&self.disk).filter(|(now, disk)| now != disk).count()
        } else {
            0
        };
    }

    /// Whether a stroke is under way.
    #[must_use]
    pub const fn in_gesture(&self) -> bool {
        self.stroke.is_some()
    }

    /// Starts a stroke: writes until [`Self::end_gesture`] are one step of undo. One under way ends first, as a step
    /// of its own.
    pub fn begin_gesture(&mut self, label: &str) {
        self.end_gesture();
        self.stroke =
            Some(Stroke { serial: next_revision(), label: label.to_owned(), found: BTreeMap::new() });
    }

    /// Ends a stroke as one step, of the runs it left other than it found them. One that changed nothing is no
    /// step, and redo stays.
    pub fn end_gesture(&mut self) {
        let Some(Stroke { label, found, .. }) = self.stroke.take() else { return };
        let runs: Vec<Run> = found
            .into_iter()
            .filter_map(|(at, old)| {
                let new = &self.bytes[at..at + old.len()];
                (new != old.as_slice()).then(|| Run { at, new: new.to_vec(), old })
            })
            .collect();
        if !runs.is_empty() {
            self.push_step(BinaryStep { label, runs });
        }
    }

    /// Ends a stroke by taking back what it did, leaving no step of undo.
    pub fn cancel_gesture(&mut self) {
        let Some(stroke) = self.stroke.take() else { return };
        for (at, old) in &stroke.found {
            if self.bytes[*at..*at + old.len()] != **old {
                self.put(*at, old);
            }
        }
    }

    /// Whether the stroke under way has left any bytes other than it found them.
    fn stroke_changed(&self) -> bool {
        self.stroke.as_ref().is_some_and(|stroke| {
            stroke.found.iter().any(|(at, old)| self.bytes[*at..*at + old.len()] != **old)
        })
    }

    /// The bytes in the stroke's runs now, and its runs, for a [`crate::DocumentSet`] to take an edit of several
    /// documents back to.
    #[must_use]
    pub fn mark(&self) -> Mark {
        let serial = self.stroke.as_ref().map(|stroke| stroke.serial);
        let found = self.stroke.as_ref().map(|stroke| stroke.found.clone());
        let now = found
            .iter()
            .flatten()
            .map(|(at, old)| (*at, self.bytes[*at..*at + old.len()].to_vec()))
            .collect();
        Mark(Marked::Binary(BinaryMark { serial, found, now }))
    }

    /// Takes the bytes back to `mark`, inside the stroke it was made in. A stroke that has ended since keeps what
    /// it did: nothing is taken back, nor by a mark of another kind of document.
    pub fn roll_back(&mut self, mark: Mark) {
        let Marked::Binary(BinaryMark { serial, found: Some(marked), now }) = mark.0 else { return };
        if self.stroke.as_ref().map(|stroke| stroke.serial) != serial {
            return;
        }
        let Some(mut stroke) = self.stroke.take() else { return };
        // Restore only the final bytes, leaving the revision alone for an unchanged mark.
        let original = stroke.found.iter().map(|(&at, old)| (at, old.as_slice()));
        let marked_bytes = now.iter().map(|(at, bytes)| (*at, bytes.as_slice()));
        for (at, then) in final_writes(original.chain(marked_bytes)) {
            if self.bytes[at..at + then.len()] != *then {
                self.put(at, then);
            }
        }
        stroke.found = marked;
        self.stroke = Some(stroke);
    }

    /// A new step of history: redo goes, and the oldest steps past the cap.
    fn push_step(&mut self, step: BinaryStep) {
        self.undo.push(Held::new(step));
        self.redo.clear();
        self.forget_past_limit();
    }

    /// Lets go of the oldest steps until what's held fits, or only the nearest is left, as text's history does.
    fn forget_past_limit(&mut self) {
        let mut held: usize = self.undo.iter().chain(&self.redo).map(|held| held.step.bytes()).sum();
        let mut gone = 0;
        while held > self.history_limit && gone + 1 < self.undo.len() {
            held -= self.undo[gone].step.bytes();
            gone += 1;
        }
        if gone > 0 {
            self.undo.drain(..gone);
            self.forgotten += gone;
        }
        let mut gone_redo = 0;
        while held > self.history_limit && self.undo.len() + self.redo.len() - gone_redo > 1 {
            held -= self.redo[gone_redo].step.bytes();
            gone_redo += 1;
        }
        if gone_redo > 0 {
            self.redo.drain(..gone_redo);
        }
    }

    /// What its completed undo and redo hold, in bytes and steps. A stroke under way holds its runs apart from it
    /// until it ends.
    #[must_use]
    pub fn history(&self) -> (usize, usize) {
        let held = self.undo.iter().chain(&self.redo).map(|held| held.step.bytes()).sum();
        (held, self.undo.len() + self.redo.len())
    }

    /// How many of the oldest steps have gone past the history's cap since it opened.
    #[must_use]
    pub const fn forgotten(&self) -> usize {
        self.forgotten
    }

    /// Why undo has nothing left, if it's because the cap took it.
    #[must_use]
    pub fn why_no_undo(&self) -> Option<String> {
        (self.undo_label().is_none() && self.forgotten > 0).then(|| {
            format!(
                "nothing older to undo: the oldest {} {} let go to keep this {}'s history under {} KiB",
                self.forgotten,
                if self.forgotten == 1 { "edit was" } else { "edits were" },
                self.kind.name,
                self.history_limit / 1024,
            )
        })
    }

    /// Sets the cap on completed history and lets go of what's now past it. The nearest undo step, or the next
    /// redo when there is no undo, stays even if it alone exceeds the cap.
    pub fn set_history_limit(&mut self, bytes: usize) {
        self.history_limit = bytes;
        self.forget_past_limit();
    }

    /// The ID of the step undo would take back. `None` with nothing to undo, or with a stroke under way that has
    /// changed the bytes, which is a step with no ID yet.
    #[must_use]
    pub fn undo_id(&self) -> Option<StepId> {
        if self.stroke_changed() { None } else { self.undo.last().map(|held| held.id) }
    }

    /// The ID of the step redo would bring back.
    #[must_use]
    pub fn redo_id(&self) -> Option<StepId> {
        self.redo.last().map(|held| held.id)
    }

    /// [`Document::forget_redo_before`](crate::Document::forget_redo_before).
    pub fn forget_redo_before(&mut self, step: StepId) {
        if self.redo.iter().any(|held| held.id < step) {
            self.redo.clear();
        }
    }

    /// Whether the step is in its undo (with `redo`, in its redo).
    #[must_use]
    pub fn holds(&self, id: StepId, redo: bool) -> bool {
        let steps = if redo { &self.redo } else { &self.undo };
        steps.iter().any(|held| held.id == id)
    }

    /// The last step of undo.
    #[must_use]
    pub fn last_step(&self) -> Option<&BinaryStep> {
        self.undo.last().map(|held| &held.step)
    }

    /// What undo would take back.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        match &self.stroke {
            Some(stroke) if self.stroke_changed() => Some(&stroke.label),
            _ => self.undo.last().map(|held| held.step.label.as_str()),
        }
    }

    /// What redo would bring back.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|held| held.step.label.as_str())
    }

    /// Takes back the last step. A stroke under way ends first.
    pub fn undo(&mut self) -> bool {
        self.end_gesture();
        let Some(held) = self.undo.pop() else { return false };
        for run in held.step.runs.iter().rev() {
            self.lay(run.at, run.new.len(), &run.old);
        }
        self.redo.push(held);
        true
    }

    /// Does the last undone step again.
    pub fn redo(&mut self) -> bool {
        self.end_gesture();
        let Some(held) = self.redo.pop() else { return false };
        for run in &held.step.runs {
            self.lay(run.at, run.old.len(), &run.new);
        }
        self.undo.push(held);
        true
    }

    /// The file changed on disk to `disk`, and its bytes replace what's here whole, as one step undo can take back.
    /// Bytes its layout refuses aren't taken, and come back: a file mid-write in another tool, or not one of its
    /// kind at all.
    pub fn take_disk(&mut self, label: &str, disk: Vec<u8>) -> Result<(), Vec<u8>> {
        if self.kind.layout.check(&disk).is_err() {
            return Err(disk);
        }
        self.end_gesture();
        if disk != self.bytes {
            self.push_step(BinaryStep::between(label, &self.bytes, &disk));
            self.bytes.clone_from(&disk);
            self.revision = next_revision();
        }
        self.disk = disk;
        self.differ = 0;
        Ok(())
    }

    /// Settles a change on disk by keeping the bytes here: the next save overwrites the file with them. `disk` is
    /// the bytes there, which needn't be one of its kind.
    pub fn keep_mine(&mut self, disk: Vec<u8>) {
        self.end_gesture();
        self.disk = disk;
        self.recount();
        // The bytes are the same, but what the journal keeps them unsaved against isn't.
        self.revision = next_revision();
    }

    /// Whether its layout would take `bytes` from its file.
    #[must_use]
    pub fn reads(&self, bytes: &[u8]) -> bool {
        self.kind.layout.check(bytes).is_ok()
    }

    /// Whether its bytes are still one of its kind, as a save asks before it writes them.
    pub fn check(&self) -> Result<(), String> {
        self.kind.layout.check(&self.bytes)
    }
}

/// A layout of the lib's own tests, which [`crate::kinds::binary`] registers in them alone: an 8-byte header (a
/// magic and a length) and a body of any bytes.
#[cfg(test)]
pub(crate) mod test_kind {
    use super::{BinaryKind, Layout};
    use std::ops::Range;

    pub(crate) struct Plain;

    pub(crate) const HEADER: usize = 8;

    impl Layout for Plain {
        fn check(&self, bytes: &[u8]) -> Result<(), String> {
            let (magic, length) = bytes.split_at_checked(4).ok_or("no header")?;
            if magic != b"TEST" {
                return Err("not a test tile".to_owned());
            }
            let length = u32::from_le_bytes(length.get(..4).ok_or("no length")?.try_into().expect("four"));
            (bytes.len() == HEADER + length as usize).then_some(()).ok_or_else(|| "the wrong size".to_owned())
        }

        fn writable(&self, bytes: &[u8]) -> Range<usize> {
            HEADER..bytes.len()
        }
    }

    pub(crate) const KIND: BinaryKind =
        BinaryKind { name: "test tile", suffix: ".testtile", layout: &Plain, importer: None };

    /// A test tile of `length` body bytes, all `fill`.
    pub(crate) fn tile(length: u32, fill: u8) -> Vec<u8> {
        let mut bytes = b"TEST".to_vec();
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.resize(HEADER + length as usize, fill);
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::test_kind::{HEADER, KIND, tile};
    use super::*;

    fn open(length: u32) -> BinaryDocument {
        BinaryDocument::open(&KIND, tile(length, 0)).expect("a tile")
    }

    #[test]
    fn a_write_of_the_header_or_past_the_end_is_refused_and_changes_nothing() {
        let mut document = open(64);
        let before = document.bytes().to_vec();
        assert!(matches!(
            document.write("w", 2, &[1, 2, 3, 4, 5, 6, 7]),
            Err(WriteRefused::NotWritable { .. })
        ));
        assert!(matches!(document.write("w", 70, &[1, 2, 3]), Err(WriteRefused::PastTheEnd { .. })));
        assert!(matches!(document.write("w", usize::MAX, &[1]), Err(WriteRefused::PastTheEnd { .. })));
        let refused = document.write_all("w", &[(HEADER, vec![1]), (0, vec![9])]);
        assert!(refused.is_err(), "a batch with a header write in it lands none of it");
        assert_eq!(document.bytes(), before);
        assert_eq!(document.history(), (0, 0));
        assert!(!document.is_dirty());
    }

    #[test]
    fn a_stroke_holds_a_place_once_however_often_it_passes() {
        let mut document = open(4096);
        document.begin_gesture("brush");
        for pass in 0..100_u8 {
            document.write("brush", HEADER + 100, &[pass + 1; 40]).expect("lands");
        }
        document.end_gesture();
        let step = document.last_step().expect("a step");
        assert_eq!(step.runs, vec![Run { at: HEADER + 100, old: vec![0; 40], new: vec![100; 40] }]);
        assert!(document.undo());
        assert_eq!(document.bytes(), tile(4096, 0), "the bytes the stroke found");
        assert!(document.redo());
        assert_eq!(document.bytes()[HEADER + 100..HEADER + 140], [100; 40]);
    }

    #[test]
    fn runs_merge_as_they_meet_or_touch_and_keep_their_first_bytes() {
        let mut document = open(256);
        document.write("seed", HEADER + 20, &[7; 4]).expect("lands");
        document.begin_gesture("brush");
        document.write("brush", HEADER + 10, &[1; 5]).expect("lands");
        document.write("brush", HEADER + 30, &[2; 5]).expect("lands");
        // Touches the first at its end, and covers the seed and the second.
        document.write("brush", HEADER + 15, &[3; 17]).expect("lands");
        // Apart from all of them.
        document.write("brush", HEADER + 100, &[4; 2]).expect("lands");
        document.end_gesture();
        let step = document.last_step().expect("a step");
        let runs: Vec<(usize, usize)> =
            step.runs.iter().map(|run| (run.at - HEADER, run.old.len())).collect();
        assert_eq!(runs, [(10, 25), (100, 2)]);
        assert_eq!(step.runs[0].old[10..14], [7; 4], "the seed's bytes, as the stroke found them");
        assert!(document.undo());
        let mut seeded = tile(256, 0);
        seeded[HEADER + 20..HEADER + 24].copy_from_slice(&[7; 4]);
        assert_eq!(document.bytes(), seeded);
    }

    #[test]
    fn a_stroke_that_changes_nothing_is_no_step_and_redo_stays() {
        let mut document = open(64);
        document.write("a", HEADER, &[5; 8]).expect("lands");
        assert!(document.undo());
        document.begin_gesture("brush");
        document.write("brush", HEADER + 20, &[9; 4]).expect("lands");
        document.write("brush", HEADER + 20, &[0; 4]).expect("lands");
        document.end_gesture();
        assert_eq!(document.redo_label(), Some("a"));
        assert_eq!(document.history().1, 1);
        assert_eq!(document.write("same", HEADER, &[0; 8]), Ok(Outcome::Unchanged));
        assert_eq!(document.history().1, 1);
    }

    #[test]
    fn dirty_is_the_bytes_against_the_file_never_the_history() {
        let mut document = open(64);
        document.write("a", HEADER + 3, &[1, 2]).expect("lands");
        assert!(document.is_dirty());
        document.write("b", HEADER + 3, &[0, 0]).expect("lands");
        assert!(!document.is_dirty(), "painted back");
        document.write("c", HEADER, &[4; 10]).expect("lands");
        document.mark_saved();
        assert!(!document.is_dirty());
        assert!(document.undo());
        assert!(document.is_dirty(), "undone past the save");
        assert!(document.redo());
        assert!(!document.is_dirty());
    }

    #[test]
    fn the_cap_lets_the_oldest_go_whole_and_keeps_the_nearest() {
        let mut document = open(4096);
        for at in 0..10 {
            document.write("w", HEADER + at * 200, &[1; 100]).expect("lands");
        }
        let nearest = document.undo_id();
        document.set_history_limit(1);
        assert_eq!(document.history().1, 1);
        assert_eq!(document.undo_id(), nearest, "the nearest undo stays, however large");
        assert_eq!(document.forgotten(), 9);
        assert!(document.why_no_undo().is_none());
        assert!(document.undo());
        assert!(document.why_no_undo().expect("says so").contains("the oldest 9 edits were let go"));
        assert!(document.is_dirty(), "the bytes are what they are");
        document.set_history_limit(HISTORY_LIMIT);
        let big = vec![3; 3000];
        document.write("big", HEADER, &big).expect("lands");
        assert!(document.history().0 > 6000, "old and new both count");
    }

    #[test]
    fn a_take_is_one_step_and_a_file_not_of_its_kind_comes_back() {
        let mut document = open(64);
        let not_one = b"nope".to_vec();
        assert_eq!(document.take_disk("take", not_one.clone()), Err(not_one));
        let mut theirs = tile(64, 0);
        theirs[HEADER + 1] = 8;
        theirs[HEADER + 60] = 9;
        document.take_disk("take", theirs.clone()).expect("taken");
        assert_eq!(document.bytes(), theirs);
        assert!(!document.is_dirty());
        assert_eq!(document.last_step().expect("a step").runs.len(), 2, "two runs far apart");
        assert!(document.undo());
        assert_eq!(document.bytes(), tile(64, 0));
        assert!(document.is_dirty());
        // Another size: one run of the whole.
        document.take_disk("bigger", tile(128, 1)).expect("taken");
        assert!(document.undo());
        assert_eq!(document.bytes(), tile(64, 0));
        assert!(document.redo());
        assert_eq!(document.bytes(), tile(128, 1));
        assert!(!document.is_dirty());
    }

    #[test]
    fn a_binary_kind_is_never_merged_and_one_side_stands_whole() {
        use crate::merge::{self, How, Side};
        let name = Path::new("cells/a.testtile");
        assert_eq!(BinaryKind::of(name).map(|kind| kind.name), Some("test tile"));
        let base = "TEST\u{4}\0\0\0abcd";
        let ours = "TEST\u{4}\0\0\0abXd";
        let theirs = "TEST\u{4}\0\0\0aYcd";
        let merged = merge::merge(name, base, ours, theirs);
        assert_eq!(merged.how, How::Refused { kind: "test tile" });
        assert_eq!(merged.text, ours, "ours stands, unmarked: a marker would break the file");
        assert_eq!(merged.conflicts.len(), 1);
        assert!(merged.summary().contains("binary document"));
        let took = merge::merge(name, base, base, theirs);
        assert_eq!((took.how, took.text.as_str()), (How::Took(Side::Theirs), theirs));
        assert_eq!(merge::binary(&KIND, b"a", b"b", b"a"), (Side::Ours, None));
    }

    #[test]
    fn a_roll_back_goes_to_the_mark_inside_the_stroke() {
        let mut document = open(64);
        document.begin_gesture("brush");
        document.write("brush", HEADER, &[1; 4]).expect("lands");
        let mark = document.mark();
        let then = document.bytes().to_vec();
        document.write("brush", HEADER + 2, &[2; 10]).expect("lands");
        document.write("brush", HEADER + 40, &[3; 4]).expect("lands");
        document.roll_back(mark);
        assert_eq!(document.bytes(), then);
        document.end_gesture();
        assert_eq!(
            document.last_step().expect("a step").runs,
            vec![Run { at: HEADER, old: vec![0; 4], new: vec![1; 4] }]
        );
    }

    #[test]
    fn overlapping_writes_and_unchanged_marks_leave_the_revision_alone() {
        let mut document = open(16);
        for held in [false, true] {
            if held {
                document.begin_gesture("stroke");
                document.write("first", HEADER, &[3]).expect("write");
            }
            let revision = document.revision();
            let mark = document.mark();
            let cancelled = [(HEADER + 2, &[1, 2][..]), (HEADER + 3, &[0]), (HEADER + 2, &[0])];
            assert_eq!(document.write_all("batch", &cancelled), Ok(Outcome::Unchanged));
            assert_eq!(document.revision(), revision);
            document.roll_back(mark);
            assert_eq!(document.revision(), revision);
        }
    }

    #[test]
    fn only_the_same_strokes_mark_can_roll_it_back() {
        let mut document = open(64);
        document.begin_gesture("first");
        document.write("first", HEADER, &[1]).expect("lands");
        let stale = document.mark();
        document.write("first", HEADER, &[2]).expect("lands");
        document.end_gesture();
        let mut other = open(64);
        other.begin_gesture("elsewhere");
        document.begin_gesture("second");
        document.write("second", HEADER + 1, &[3]).expect("lands");
        let revision = document.revision();
        document.roll_back(stale);
        document.roll_back(other.mark());
        assert_eq!(document.revision(), revision);
        assert_eq!(&document.bytes()[HEADER..HEADER + 2], &[2, 3]);
        document.cancel_gesture();
        assert_eq!(&document.bytes()[HEADER..HEADER + 2], &[2, 0]);
        assert!(document.undo());
        assert!(!document.is_dirty());
    }
}
