//! The documents open at once, by the ID each file's sidecar gives it, and what's true of each on disk.
//!
//! **Dirty** is one thing: the bytes here differ from those of the last save or take. Nothing else counts, so
//! an edit undone is clean, and a file saved elsewhere with these same bytes is clean too. [`Document`] holds
//! the bytes, and this says when they change, because it does the looking.
//!
//! The file on disk is a person's too. [`DocumentSet::refresh`] looks in passing, and is tolerant, since a
//! file can be mid-save in someone's editor: a change is taken if there's nothing here to lose, and waits in
//! [`DocumentSet::conflict`] if there is. A file that's gone is looked for by its ID, so a rename with its
//! sidecar costs nothing. [`DocumentSet::refresh_moved`] looks the same way but reads only a file whose length or
//! modified time moved, for a timer that looks often (M6 T12b: a district's zone is 4 MB). [`DocumentSet::save`]
//! looks harder, and writes over nothing it hasn't checked.
//!
//! It keeps its last look at the sidecars, so opening a file walks nothing if that look knows the file's
//! sidecar and nothing else claims its ID. Anything else that look says is checked by another before it's
//! believed: a refusal, a new ID, a file gone. Someone calls [`DocumentSet::rescan`] on a timer, which also says
//! when a document open here turns out to have a copy. A timer on a thread that mustn't wait for a walk makes it
//! elsewhere (M6 T12g): [`DocumentSet::look_order`] says what to walk, [`LookOrder::make`] walks it on any thread,
//! and [`DocumentSet::land`] takes what it found, unless the set's look changed meanwhile.
//! [`DocumentSet::look_changes`] moves only when a look found something new, for a listing made from the look.
//!
//! [`AnyDocument`] is what a panel that doesn't care about the kind sees: an inspector over a walker, a list
//! of what's unsaved. A binary document (M6 T13a, [`crate::binary`]) is in the same set, by its sidecar's ID
//! too: what the set does with a file it does with its bytes ([`FileDocument`]), so a save, a look at the files,
//! a set step, the journal and [`DocumentSet::dirty`] see one as they see a text, and [`DocumentSet::binary`]
//! gives it to edit.
//!
//! An edit of several documents at once is a [`SetStep`] over each one's own step: [`steps`] says how.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::{fs, io};

use bevy_reflect::{FromReflect, GetTypeRegistration, PartialReflect, Reflect, TypeRegistry, Typed};
use sapphire_assets::AssetId;

use crate::binary::{BinaryDocument, BinaryKind};
use crate::disk::{self, Temporary};
use crate::document::{Document, Mark, Outcome, Rebased, Refused, StepId, UnsavedMark};
use crate::identity::{self, IdentityError, Sidecars};
use crate::journal::{self, JournalEntry, Unsaved};
use crate::kinds::Schema;
use crate::path::PropertyPath;
use crate::record::HistoryStep;
use crate::walk::Property;

pub mod steps;

pub use steps::{HistoryError, SetStep, Took};

/// A document as the set holds it, whatever it holds (M6 T13a): its bytes, whether they're saved, its history and
/// what its file held. A text document ([`AnyDocument`]) and a binary one ([`BinaryDocument`]) are each one, so a
/// save, a look at the files, a set step, the journal and the list of what's unsaved see either alike.
pub trait FileDocument: Any {
    /// What a save writes: a text's bytes, or a binary document's.
    fn bytes(&self) -> &[u8];
    /// [`Document::revision`].
    fn revision(&self) -> u64;
    fn is_dirty(&self) -> bool;
    fn begin_gesture(&mut self, label: &str);
    fn end_gesture(&mut self);
    fn cancel_gesture(&mut self);
    fn in_gesture(&self) -> bool;
    fn undo_label(&self) -> Option<&str>;
    fn redo_label(&self) -> Option<&str>;
    fn undo(&mut self) -> bool;
    fn redo(&mut self) -> bool;
    /// [`Document::undo_id`].
    fn undo_id(&self) -> Option<StepId>;
    /// [`Document::redo_id`].
    fn redo_id(&self) -> Option<StepId>;
    /// [`Document::forget_redo_before`].
    fn forget_redo_before(&mut self, step: StepId);
    /// [`Document::holds`].
    fn holds(&self, id: StepId, redo: bool) -> bool;
    /// [`Document::mark`].
    fn mark(&self) -> Mark;
    /// [`Document::roll_back`].
    fn roll_back(&mut self, mark: Mark);
    /// Keeps a text's log of changes for a [`Self::mark`] taken now, until [`Self::release_log`] (M6 T12d): what a
    /// set's `together` does around its edit. Nothing for a document whose mark holds what it takes back.
    fn hold_log(&mut self) {}
    /// Lets go of a [`Self::hold_log`]: with the last under way, of the text's log, whose marks then take nothing
    /// back. A call with none under way empties the log of a `together` under way, so only a set's own edit calls it.
    fn release_log(&mut self) {}
    /// [`Document::why_no_undo`].
    fn why_no_undo(&self) -> Option<String>;
    /// [`Document::forgotten`].
    fn forgotten(&self) -> usize;
    /// [`Document::set_history_limit`].
    fn set_history_limit(&mut self, bytes: usize);
    /// What its history holds: bytes, then steps.
    fn history(&self) -> (usize, usize);
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    /// Its text and reflection half, if it's a text document.
    fn as_text(&self) -> Option<&dyn AnyDocument>;
    /// The same, to edit.
    fn as_text_mut(&mut self) -> Option<&mut (dyn AnyDocument + 'static)>;
    #[doc(hidden)]
    fn disk(&self) -> &[u8];
    #[doc(hidden)]
    fn mark_saved(&mut self);
    /// Whether it could take these bytes from its file: text, for a text document, and one its layout passes, for
    /// a binary one. Anything else is a file mid-save, or not a document of its kind: it waits.
    #[doc(hidden)]
    fn reads(&self, bytes: &[u8]) -> bool;
    /// Whether what a save would write is a document of its kind. A text is, whatever it says: a person may save
    /// one with issues.
    #[doc(hidden)]
    fn check(&self) -> Result<(), String>;
    /// Takes the file's bytes, as a step undo can take back; bytes it can't take come back.
    #[doc(hidden)]
    fn take_disk(&mut self, label: &str, disk: Vec<u8>) -> Result<(), Vec<u8>>;
    #[doc(hidden)]
    fn keep_mine(&mut self, disk: Vec<u8>);
}

/// A text document, whatever its kind: what a panel that doesn't care about the kind sees, over what the set needs
/// of any document ([`FileDocument`]).
pub trait AnyDocument: FileDocument {
    fn text(&self) -> &str;
    /// Why it can't be edited now, if it can't.
    fn failure_message(&self) -> Option<String>;
    /// What's wrong with it that a person may mean to fix.
    fn issues(&self) -> Vec<String>;
    /// Every property the walker finds, with where the text writes it.
    fn properties(&self) -> Vec<Property>;
    /// [`Document::properties_under`].
    fn properties_under(&self, path: &PropertyPath) -> Result<Vec<Property>, Refused>;
    /// Its value, for a walker to read properties from.
    fn value_reflect(&self) -> Option<&dyn PartialReflect>;
    fn registry(&self) -> &TypeRegistry;
    /// [`Document::set_text`].
    fn set_ron(&mut self, label: &str, path: &PropertyPath, ron: &str) -> Result<Outcome, Refused>;
    /// [`Document::set_literal`].
    fn set_spelled(&mut self, label: &str, path: &PropertyPath, literal: &str) -> Result<Outcome, Refused>;
    /// [`Document::set_literal_placed`].
    fn set_spelled_at(
        &mut self,
        label: &str,
        path: &PropertyPath,
        place: Option<&PropertyPath>,
        literal: &str,
    ) -> Result<Outcome, Refused>;
    /// [`Document::insert_blank`].
    fn insert_blank(&mut self, label: &str, list: &PropertyPath) -> Result<Outcome, Refused>;
    /// [`Document::pick_variant`].
    fn pick_variant(&mut self, label: &str, path: &PropertyPath, name: &str) -> Result<Outcome, Refused>;
    /// [`Document::remove`].
    fn remove_entry(&mut self, label: &str, path: &PropertyPath) -> Result<Outcome, Refused>;
    /// [`Document::unsaved`].
    fn unsaved(&self) -> Option<Vec<HistoryStep>>;
    #[doc(hidden)]
    fn unsaved_ids(&self) -> Vec<StepId> {
        Vec::new()
    }
    /// Whether undoing or redoing to the saved text crosses this step. Unknown if history can't say.
    fn crosses_save(&self, id: StepId) -> Option<bool>;
    /// [`Document::unsaved_mark`].
    fn unsaved_mark(&self) -> Option<UnsavedMark>;
    /// [`Document::gesture_step`].
    fn gesture_step(&self) -> Option<HistoryStep>;
    #[doc(hidden)]
    fn rebase_on_disk(&mut self, disk: String) -> Rebased;
    #[doc(hidden)]
    fn preview_rebase(&self, _disk: &str) -> Rebased {
        Rebased { beneath: self.is_dirty(), ..Rebased::default() }
    }
}

impl<T> FileDocument for Document<T>
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    fn bytes(&self) -> &[u8] {
        self.text().as_bytes()
    }

    fn revision(&self) -> u64 {
        Self::revision(self)
    }

    fn is_dirty(&self) -> bool {
        Self::is_dirty(self)
    }

    fn begin_gesture(&mut self, label: &str) {
        Self::begin_gesture(self, label);
    }

    fn end_gesture(&mut self) {
        Self::end_gesture(self);
    }

    fn cancel_gesture(&mut self) {
        Self::cancel_gesture(self);
    }

    fn in_gesture(&self) -> bool {
        Self::in_gesture(self)
    }

    fn undo_label(&self) -> Option<&str> {
        Self::undo_label(self)
    }

    fn redo_label(&self) -> Option<&str> {
        Self::redo_label(self)
    }

    fn undo(&mut self) -> bool {
        Self::undo(self)
    }

    fn redo(&mut self) -> bool {
        Self::redo(self)
    }

    fn undo_id(&self) -> Option<StepId> {
        Self::undo_id(self)
    }

    fn redo_id(&self) -> Option<StepId> {
        Self::redo_id(self)
    }

    fn forget_redo_before(&mut self, step: StepId) {
        Self::forget_redo_before(self, step);
    }

    fn holds(&self, id: StepId, redo: bool) -> bool {
        Self::holds(self, id, redo)
    }

    fn mark(&self) -> Mark {
        Self::mark(self)
    }

    fn roll_back(&mut self, mark: Mark) {
        Self::roll_back(self, mark);
    }

    fn hold_log(&mut self) {
        Self::hold_log(self);
    }

    fn release_log(&mut self) {
        Self::release_log(self);
    }

    fn why_no_undo(&self) -> Option<String> {
        Self::why_no_undo(self)
    }

    fn forgotten(&self) -> usize {
        Self::forgotten(self)
    }

    fn set_history_limit(&mut self, bytes: usize) {
        Self::set_history_limit(self, bytes);
    }

    fn history(&self) -> (usize, usize) {
        Self::history(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_text(&self) -> Option<&dyn AnyDocument> {
        Some(self)
    }

    fn as_text_mut(&mut self) -> Option<&mut (dyn AnyDocument + 'static)> {
        Some(self)
    }

    fn disk(&self) -> &[u8] {
        Self::disk(self)
    }

    fn mark_saved(&mut self) {
        Self::mark_saved(self);
    }

    fn reads(&self, bytes: &[u8]) -> bool {
        std::str::from_utf8(bytes).is_ok()
    }

    fn check(&self) -> Result<(), String> {
        Ok(())
    }

    fn take_disk(&mut self, label: &str, disk: Vec<u8>) -> Result<(), Vec<u8>> {
        let disk = String::from_utf8(disk).map_err(std::string::FromUtf8Error::into_bytes)?;
        Self::take_disk(self, label, disk);
        Ok(())
    }

    fn keep_mine(&mut self, disk: Vec<u8>) {
        Self::keep_mine(self, disk);
    }
}

impl<T> AnyDocument for Document<T>
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    fn text(&self) -> &str {
        Self::text(self)
    }

    fn failure_message(&self) -> Option<String> {
        self.failure().map(|failure| failure.message().to_owned())
    }

    fn issues(&self) -> Vec<String> {
        Self::issues(self)
    }

    fn properties(&self) -> Vec<Property> {
        Self::properties(self)
    }

    fn properties_under(&self, path: &PropertyPath) -> Result<Vec<Property>, Refused> {
        Self::properties_under(self, path)
    }

    fn value_reflect(&self) -> Option<&dyn PartialReflect> {
        self.value().map(PartialReflect::as_partial_reflect)
    }

    fn registry(&self) -> &TypeRegistry {
        Self::registry(self)
    }

    fn set_ron(&mut self, label: &str, path: &PropertyPath, ron: &str) -> Result<Outcome, Refused> {
        self.set_text(label, path, ron)
    }

    fn set_spelled(&mut self, label: &str, path: &PropertyPath, literal: &str) -> Result<Outcome, Refused> {
        self.set_literal(label, path, literal)
    }

    fn set_spelled_at(
        &mut self,
        label: &str,
        path: &PropertyPath,
        place: Option<&PropertyPath>,
        literal: &str,
    ) -> Result<Outcome, Refused> {
        self.set_literal_placed(label, path, place, literal)
    }

    fn insert_blank(&mut self, label: &str, list: &PropertyPath) -> Result<Outcome, Refused> {
        Self::insert_blank(self, label, list)
    }

    fn pick_variant(&mut self, label: &str, path: &PropertyPath, name: &str) -> Result<Outcome, Refused> {
        Self::pick_variant(self, label, path, name)
    }

    fn remove_entry(&mut self, label: &str, path: &PropertyPath) -> Result<Outcome, Refused> {
        self.remove(label, path)
    }

    fn unsaved(&self) -> Option<Vec<HistoryStep>> {
        Self::unsaved(self)
    }

    fn unsaved_ids(&self) -> Vec<StepId> {
        Self::unsaved_ids(self)
    }

    fn crosses_save(&self, id: StepId) -> Option<bool> {
        Self::crosses_save(self, id)
    }

    fn unsaved_mark(&self) -> Option<UnsavedMark> {
        Self::unsaved_mark(self)
    }

    fn gesture_step(&self) -> Option<HistoryStep> {
        Self::gesture_step(self)
    }

    fn rebase_on_disk(&mut self, disk: String) -> Rebased {
        Self::rebase_on_disk(self, disk)
    }

    fn preview_rebase(&self, disk: &str) -> Rebased {
        Self::preview_rebase(self, disk)
    }
}

impl FileDocument for BinaryDocument {
    fn bytes(&self) -> &[u8] {
        Self::bytes(self)
    }

    fn revision(&self) -> u64 {
        Self::revision(self)
    }

    fn is_dirty(&self) -> bool {
        Self::is_dirty(self)
    }

    fn begin_gesture(&mut self, label: &str) {
        Self::begin_gesture(self, label);
    }

    fn end_gesture(&mut self) {
        Self::end_gesture(self);
    }

    fn cancel_gesture(&mut self) {
        Self::cancel_gesture(self);
    }

    fn in_gesture(&self) -> bool {
        Self::in_gesture(self)
    }

    fn undo_label(&self) -> Option<&str> {
        Self::undo_label(self)
    }

    fn redo_label(&self) -> Option<&str> {
        Self::redo_label(self)
    }

    fn undo(&mut self) -> bool {
        Self::undo(self)
    }

    fn redo(&mut self) -> bool {
        Self::redo(self)
    }

    fn undo_id(&self) -> Option<StepId> {
        Self::undo_id(self)
    }

    fn redo_id(&self) -> Option<StepId> {
        Self::redo_id(self)
    }

    fn forget_redo_before(&mut self, step: StepId) {
        Self::forget_redo_before(self, step);
    }

    fn holds(&self, id: StepId, redo: bool) -> bool {
        Self::holds(self, id, redo)
    }

    fn mark(&self) -> Mark {
        Self::mark(self)
    }

    fn roll_back(&mut self, mark: Mark) {
        Self::roll_back(self, mark);
    }

    fn why_no_undo(&self) -> Option<String> {
        Self::why_no_undo(self)
    }

    fn forgotten(&self) -> usize {
        Self::forgotten(self)
    }

    fn set_history_limit(&mut self, bytes: usize) {
        Self::set_history_limit(self, bytes);
    }

    fn history(&self) -> (usize, usize) {
        Self::history(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn as_text(&self) -> Option<&dyn AnyDocument> {
        None
    }

    fn as_text_mut(&mut self) -> Option<&mut (dyn AnyDocument + 'static)> {
        None
    }

    fn disk(&self) -> &[u8] {
        Self::disk(self)
    }

    fn mark_saved(&mut self) {
        Self::mark_saved(self);
    }

    fn reads(&self, bytes: &[u8]) -> bool {
        Self::reads(self, bytes)
    }

    fn check(&self) -> Result<(), String> {
        Self::check(self)
    }

    fn take_disk(&mut self, label: &str, disk: Vec<u8>) -> Result<(), Vec<u8>> {
        Self::take_disk(self, label, disk)
    }

    fn keep_mine(&mut self, disk: Vec<u8>) {
        Self::keep_mine(self, disk);
    }
}

/// Why a document couldn't be opened, made, moved or saved.
#[derive(Debug, thiserror::Error)]
pub enum SetError {
    #[error(transparent)]
    Identity(#[from] IdentityError),
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{}: isn't UTF-8 text", path.display())]
    NotText { path: PathBuf },
    #[error("{} is there already: nothing was changed", path.display())]
    AlreadyThere { path: PathBuf },
    /// Moving the sidecar failed, and restoring the source failed too. Both failures and the remaining
    /// source/sidecar paths are reported so the files can be reunited before another save.
    #[error("moving the sidecar failed: {why}; restoring {} from {} failed: {rollback}. Reunite the source at {} with its sidecar at {} before saving", from.display(), to.display(), to.display(), identity::sidecar_path(from).display())]
    MoveIncomplete { from: PathBuf, to: PathBuf, why: String, rollback: String },
    #[error("{}: this isn't a document of that kind: {why}", path.display())]
    DoesNotRead { path: PathBuf, why: String },
    #[error("{} changed on disk since it was read: nothing was saved", path.display())]
    ChangedOnDisk { path: PathBuf },
    #[error("no document with the ID {0} is open")]
    NotOpen(AssetId),
    /// A journal's entry doesn't agree with itself: it's left where it is, for a person to read.
    #[error("{}: the journal's entry can't be taken: {why}", path.display())]
    Journal { path: PathBuf, why: String },
    /// A journal's entry is of a document open here with edits of its own, which taking it would lose.
    #[error("{} is open with edits of its own: save or undo them first", path.display())]
    OpenWithEdits { path: PathBuf },
    #[error("Recover the matching layer move in {} before saving, or close without saving to discard the recovered part", path.display())]
    IncompleteMove { path: PathBuf },
}

/// What a look at the files found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Noticed {
    /// It changed on disk, there was nothing here to lose, and undo can take that back.
    Taken { id: AssetId },
    /// It changed on disk and there are edits here: [`DocumentSet::conflict`] holds what it says.
    Conflict { id: AssetId },
    /// It's somewhere else now, with its sidecar.
    Moved { id: AssetId, from: PathBuf, to: PathBuf },
    /// It's gone, and no sidecar under the roots says where. A save writes it again.
    Gone { id: AssetId },
    /// A second sidecar holds its ID: a copy, most likely, made since it opened. What's open stays open, and
    /// neither file opens again until a person deletes the copy's sidecar.
    Duplicated { id: AssetId, first: PathBuf, second: PathBuf },
}

/// Makes `sidecars` a set's `look`, moving `look_changes` if it differs: [`DocumentSet::look_changes`].
fn install(look: &mut Arc<Sidecars>, look_changes: &mut u64, sidecars: Sidecars) {
    if **look != sidecars {
        *look = Arc::new(sidecars);
        *look_changes += 1;
    }
}

/// A look at the roots to make on any thread: what to walk, and the set's look to compare what it finds with
/// ([`DocumentSet::look_order`], M6 T12g).
#[derive(Debug)]
pub struct LookOrder {
    roots: Vec<PathBuf>,
    last: Arc<Sidecars>,
    look_changes: u64,
}

impl LookOrder {
    /// Walks the roots, reading each sidecar, and compares what it found with the set's look, here and not on the
    /// thread that lands it. A thread that mustn't wait calls this on another.
    #[must_use]
    pub fn make(self) -> Look {
        let found = Sidecars::scan(&self.roots)
            .map(|sidecars| if sidecars == *self.last { Found::Same } else { Found::New(sidecars) });
        Look { roots: self.roots, look_changes: self.look_changes, found }
    }
}

/// A look at the roots made from a [`LookOrder`], for [`DocumentSet::land`].
#[derive(Debug)]
pub struct Look {
    roots: Vec<PathBuf>,
    look_changes: u64,
    found: Result<Found, IdentityError>,
}

impl Look {
    /// Whether it found anything the set's look at its order didn't hold (or failed): `false` for a look that
    /// found the same.
    #[must_use]
    pub const fn found_new(&self) -> bool {
        !matches!(self.found, Ok(Found::Same))
    }
}

/// What a walk found, against the look it was compared with.
#[derive(Debug)]
enum Found {
    Same,
    New(Sidecars),
}

/// What the documents open cost, for a panel and a log (R9). There's no budget for it in §3.2, since a tool's
/// memory isn't on a device: this says where a long session's went.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DocumentStats {
    pub open: usize,
    pub dirty: usize,
    pub conflicts: usize,
    pub steps: usize,
    pub history_bytes: usize,
    /// Steps let go past the cap.
    pub forgotten: usize,
    /// What the documents hold, text or binary.
    pub bytes: usize,
    /// How many times it has walked the roots.
    pub scans: u64,
    /// How many times a look at the files ([`DocumentSet::refresh`] or [`DocumentSet::refresh_moved`]) has read an
    /// open file whole (M6 T12b).
    pub reads: u64,
    /// Steps of several documents at once that a document open still holds a part of.
    pub set_steps: usize,
}

/// Whether headless cleanup may discard this file's unsaved bytes.
enum Recovery {
    None,
    Pending,
    /// Taking the disk copy settles the recovery, but Undo can reverse that choice.
    Taken(StepId),
}

struct OpenFile {
    path: PathBuf,
    importer: Option<&'static str>,
    document: Box<dyn FileDocument>,
    /// What the file held when it changed on disk while there were edits here, or changed to something that
    /// can't be taken.
    conflict: Option<Vec<u8>>,
    /// Taken back from a journal whose entry couldn't say what its edits began on, from a file that had moved on
    /// or gone: the document's `disk` is no bytes the file held, so whatever the file holds is a conflict until it
    /// holds the document's own bytes or a person settles it ([`settle`]). An empty file is one too.
    base_unknown: bool,
    recovery: Recovery,
    /// Layer moves that differ from the file's last save. Keep their identities outside
    /// undo history, since branching after Undo can drop the very step that crossed a save.
    pending_moves: BTreeSet<AssetId>,
    /// Whether [`Noticed::Gone`] has been said, so it's said once.
    gone: bool,
    /// The same of [`Noticed::Duplicated`].
    duplicated: bool,
    /// The file's length and modified time when a look at the files last read it whole, taken before the read:
    /// [`DocumentSet::refresh_moved`] reads it again only once they move. `None` until a look reads it.
    stamp: Option<Stamp>,
}

impl OpenFile {
    /// Applying, undoing or redoing the same move reverses this file's save state.
    /// A binary stroke can share the gesture, but only text entries carry move IDs.
    fn cross_layer_move(&mut self, key: AssetId) {
        if self.document.as_text().is_some() && !self.pending_moves.remove(&key) {
            self.pending_moves.insert(key);
        }
    }

    fn pending_recovery(&self) -> bool {
        match self.recovery {
            Recovery::None => false,
            Recovery::Pending => true,
            // A new edit after Undo discards the redo step. If history no longer
            // proves the disk choice is in effect, keep the dirty document.
            Recovery::Taken(step) => !self.document.holds(step, false),
        }
    }
}

/// What a file's metadata says of it, which moves when it's written: its length, and its modified time where the
/// file system keeps one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

impl Stamp {
    fn of(metadata: &fs::Metadata) -> Self {
        Self { len: metadata.len(), modified: metadata.modified().ok() }
    }
}

impl std::fmt::Debug for DocumentSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocumentSet").field("roots", &self.roots).field("stats", &self.stats()).finish()
    }
}

/// The documents open, by ID.
pub struct DocumentSet {
    roots: Vec<PathBuf>,
    /// The last look at the sidecars under the roots, shared with a look being made elsewhere, which compares
    /// what it finds with it ([`LookOrder`]).
    sidecars: Arc<Sidecars>,
    scans: u64,
    /// [`Self::look_changes`].
    look_changes: u64,
    /// [`DocumentStats::reads`].
    reads: u64,
    files: BTreeMap<AssetId, OpenFile>,
    /// Steps of several documents at once, oldest first: see [`steps`].
    steps: Vec<SetStep>,
    /// The set's gesture under way.
    gesture: Option<steps::SetGesture>,
    /// How many times the set's gesture has begun or ended: see [`Self::gestures`].
    gestures: u64,
}

impl DocumentSet {
    /// A set that finds a moved file, and a second claim on an ID, under `roots`.
    #[must_use]
    pub fn new(roots: Vec<PathBuf>) -> Self {
        Self {
            roots,
            sidecars: Arc::default(),
            scans: 0,
            look_changes: 0,
            reads: 0,
            files: BTreeMap::new(),
            steps: Vec::new(),
            gesture: None,
            gestures: 0,
        }
    }

    /// The roots it looks under.
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Looks under other roots from now on, keeping what's open.
    pub fn set_roots(&mut self, roots: Vec<PathBuf>) {
        if roots != self.roots {
            self.roots = roots;
            self.sidecars = Arc::default();
            // A look made under the old roots is no look under these, whatever it found.
            self.look_changes += 1;
        }
    }

    /// Walks the roots again, and says what that shows of the documents open: a file that's gone or moved is
    /// [`Self::refresh`]'s to say. A walk that fails leaves the last look standing.
    pub fn rescan(&mut self) -> Result<Vec<Noticed>, IdentityError> {
        let look = self.look_order().make();
        // Nothing can have changed the set's look between the order and its landing.
        self.land(look).map(Option::unwrap_or_default)
    }

    /// What a look at the roots made elsewhere is to walk, and the look it's to be compared with (M6 T12g).
    #[must_use]
    pub fn look_order(&self) -> LookOrder {
        LookOrder {
            roots: self.roots.clone(),
            last: Arc::clone(&self.sidecars),
            look_changes: self.look_changes,
        }
    }

    /// Takes a look made from [`Self::look_order`], as [`Self::rescan`] would have taken its walk, and says what
    /// it shows of the documents open. `Ok(None)` if the set's look changed since the order (a walk of its own, a
    /// sidecar noted, other roots): the walk may have passed a folder before the change, so it's dropped, and the
    /// next look is the one to trust. A walk that failed leaves the last look standing, as [`Self::rescan`] does.
    pub fn land(&mut self, look: Look) -> Result<Option<Vec<Noticed>>, IdentityError> {
        if look.look_changes != self.look_changes || look.roots != self.roots {
            return Ok(None);
        }
        self.scans += 1;
        match look.found? {
            Found::Same => {}
            Found::New(sidecars) => {
                self.sidecars = Arc::new(sidecars);
                self.look_changes += 1;
            }
        }
        Ok(Some(self.check_claims()))
    }

    /// What the last look says of the documents open: a second sidecar claiming one's ID, said once.
    fn check_claims(&mut self) -> Vec<Noticed> {
        let mut noticed = Vec::new();
        for (id, file) in &mut self.files {
            match self.sidecars.check_one_claim(*id) {
                Err(IdentityError::Duplicate { id, first, second }) => {
                    if !std::mem::replace(&mut file.duplicated, true) {
                        noticed.push(Noticed::Duplicated { id, first, second });
                    }
                }
                _ => file.duplicated = false,
            }
        }
        noticed
    }

    fn look(&mut self) -> Result<(), IdentityError> {
        self.scans += 1;
        self.install(Sidecars::scan(&self.roots)?);
        Ok(())
    }

    /// Makes `sidecars` the set's look: [`Self::look_changes`] moves if it differs from the last.
    fn install(&mut self, sidecars: Sidecars) {
        install(&mut self.sidecars, &mut self.look_changes, sidecars);
    }

    /// Adds a sidecar just written to the set's look: [`Self::look_changes`] moves if the look didn't hold it.
    fn note(&mut self, sidecar: PathBuf, id: AssetId) {
        if !self.sidecars.holds_claim(&sidecar, id) && Arc::make_mut(&mut self.sidecars).note(sidecar, id) {
            self.look_changes += 1;
        }
    }

    /// Where the file with this ID is, by the last look at the sidecars, or by a new one if that can't say.
    pub fn find(&mut self, id: AssetId) -> Option<PathBuf> {
        if let Some(path) = self.sidecars.source_of(id) {
            return Some(path);
        }
        self.look().ok()?;
        self.sidecars.source_of(id)
    }

    /// How many looks at what's under the roots the set has made: [`DocumentStats::scans`], with nothing else
    /// counted.
    #[must_use]
    pub const fn scans(&self) -> u64 {
        self.scans
    }

    /// How many times the set's look at what's under the roots has changed (M6 T12g): a look that found what the
    /// last one did moves [`Self::scans`] and not this, so whatever is made from the look (a browser's listing) is
    /// made again only when this moves. A sidecar noted and other roots move it too.
    #[must_use]
    pub const fn look_changes(&self) -> u64 {
        self.look_changes
    }

    /// The last look at what's under the roots: [`Self::rescan`] makes a new one.
    #[must_use]
    pub fn sidecars(&self) -> &Sidecars {
        &self.sidecars
    }

    /// The ID of the file at `path`. The last look answers if it can say yes. Anything else it would say gets
    /// another look first: it may be older than whatever it's about.
    fn identify(&mut self, path: &Path, importer: Option<&str>) -> Result<AssetId, SetError> {
        let sidecar = identity::sidecar_path(path);
        let known = identity::read_id(&sidecar).is_ok_and(|id| self.sidecars.knows_alone(&sidecar, id));
        if !known {
            self.look()?;
        }
        let id = identity::identify(path, importer, &self.sidecars)?;
        self.note(sidecar, id);
        Ok(id)
    }

    /// Opens the document at `path`, or gives the one already open there. It has a sidecar when this returns,
    /// or an error says why it can't: see [`crate::identity`].
    pub fn open<T>(
        &mut self,
        path: &Path,
        schema: Schema<T>,
        registry: Arc<TypeRegistry>,
    ) -> Result<AssetId, SetError>
    where
        T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
    {
        self.open_with(path, schema.importer, |text| Document::open(text, schema, registry))
    }

    /// Only a built-in kind can opt its files into deterministic reads. A document already
    /// open under a caller's schema keeps that schema and its original undo behavior.
    pub(crate) fn open_with<T>(
        &mut self,
        path: &Path,
        importer: Option<&'static str>,
        open: impl FnOnce(String) -> Document<T>,
    ) -> Result<AssetId, SetError>
    where
        T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
    {
        let bytes = fs::read(path).map_err(|source| SetError::Io { path: path.to_owned(), source })?;
        let text = String::from_utf8(bytes).map_err(|_| SetError::NotText { path: path.to_owned() })?;
        let id = self.identify(path, importer)?;
        if self.open_already(id, path, |open| {
            open.importer == importer && open.document.as_any().is::<Document<T>>()
        })? {
            return Ok(id);
        }
        self.insert_file(id, path, importer, Box::new(open(text)));
        Ok(id)
    }

    /// Opens the binary document at `path` as a document of `kind` (M6 T13a), or gives the one already open there.
    /// Bytes its layout refuses don't open. It has a sidecar when this returns, as a text does.
    pub fn open_binary(&mut self, path: &Path, kind: &'static BinaryKind) -> Result<AssetId, SetError> {
        let bytes = fs::read(path).map_err(|source| SetError::Io { path: path.to_owned(), source })?;
        let document = BinaryDocument::open(kind, bytes)
            .map_err(|why| SetError::DoesNotRead { path: path.to_owned(), why })?;
        let id = self.identify(path, kind.importer)?;
        if self.open_already(id, path, |open| {
            open.document.as_any().downcast_ref::<BinaryDocument>().is_some_and(|held| {
                let held = held.kind();
                held.name == kind.name && held.suffix == kind.suffix && held.importer == kind.importer
            })
        })? {
            return Ok(id);
        }
        self.insert_file(id, path, kind.importer, Box::new(document));
        Ok(id)
    }

    /// Whether the document with this ID is open already: at `path`, or at a place it has moved from without a look
    /// since, whatever has its name there now. Open somewhere else, it's a copy.
    fn open_already(
        &mut self,
        id: AssetId,
        path: &Path,
        accepts: impl FnOnce(&OpenFile) -> bool,
    ) -> Result<bool, SetError> {
        let Some(open) = self.files.get_mut(&id) else { return Ok(false) };
        if identity::same_place(&open.path, path) || !open.path.exists() || name_lost(&open.path, id) {
            if !accepts(open) {
                return Err(SetError::DoesNotRead {
                    path: path.to_owned(),
                    why: "already open as a different kind of document".to_owned(),
                });
            }
            open.path = path.to_owned();
            return Ok(true);
        }
        Err(IdentityError::Duplicate {
            id,
            first: identity::sidecar_path(&open.path),
            second: identity::sidecar_path(path),
        }
        .into())
    }

    /// Makes a new document at `path` holding `text`, which has to read as its kind, and its sidecar beside
    /// it, with a fresh ID. It refuses a path anything's at, and a place where a sidecar is waiting for a file
    /// that moved. The document's written first, since a crash between the two leaves a file that gets an ID when
    /// it opens. If its sidecar can't be written, it's removed again.
    pub fn create<T>(
        &mut self,
        path: &Path,
        text: &str,
        schema: Schema<T>,
        registry: Arc<TypeRegistry>,
    ) -> Result<AssetId, SetError>
    where
        T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
    {
        self.create_as(path, text, schema, registry, None)
    }

    /// [`Self::create`] with the sidecar's ID given (M6 T21), as a script that makes a document names it so that a
    /// run repeats byte for byte; `None` draws a fresh one. An ID a sidecar under the roots or an open document
    /// holds already is refused, as two sidecars holding one would be.
    pub fn create_as<T>(
        &mut self,
        path: &Path,
        text: &str,
        schema: Schema<T>,
        registry: Arc<TypeRegistry>,
        id: Option<AssetId>,
    ) -> Result<AssetId, SetError>
    where
        T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
    {
        (schema.parse)(text).map_err(|why| SetError::DoesNotRead { path: path.to_owned(), why })?;
        let id = self.create_file(path, text.as_bytes(), schema.importer, id)?;
        let document = Document::open(text.to_owned(), schema, registry);
        self.insert_file(id, path, schema.importer, Box::new(document));
        Ok(id)
    }

    /// Makes a new binary document of `kind` at `path` holding `bytes`, which its layout has to pass, and its
    /// sidecar beside it, as [`Self::create`] makes a text.
    pub fn create_binary(
        &mut self,
        path: &Path,
        bytes: Vec<u8>,
        kind: &'static BinaryKind,
    ) -> Result<AssetId, SetError> {
        let document = BinaryDocument::open(kind, bytes)
            .map_err(|why| SetError::DoesNotRead { path: path.to_owned(), why })?;
        let id = self.create_file(path, document.bytes(), kind.importer, None)?;
        self.insert_file(id, path, kind.importer, Box::new(document));
        Ok(id)
    }

    /// Writes a new file and its sidecar, for [`Self::create_as`] and [`Self::create_binary`]: the file first,
    /// whole, over nothing, with the ID `id` or a fresh one.
    fn create_file(
        &mut self,
        path: &Path,
        bytes: &[u8],
        importer: Option<&str>,
        id: Option<AssetId>,
    ) -> Result<AssetId, SetError> {
        if fs::symlink_metadata(path).is_ok() {
            return Err(SetError::AlreadyThere { path: path.to_owned() });
        }
        let sidecar = identity::sidecar_path(path);
        if fs::symlink_metadata(&sidecar).is_ok() {
            return Err(IdentityError::SidecarWaiting { path: sidecar }.into());
        }
        let id = match id {
            Some(id) => {
                self.look()?;
                let held = self.sidecars.reservation(id);
                let held =
                    held.or_else(|| self.files.get(&id).map(|open| identity::sidecar_path(&open.path)));
                if let Some(first) = held {
                    return Err(IdentityError::Duplicate { id, first, second: sidecar }.into());
                }
                id
            }
            None => identity::new_id()?,
        };
        let written = disk::create_whole(path, bytes)
            .map_err(|source| SetError::Io { path: path.to_owned(), source })?;
        if !written {
            return Err(SetError::AlreadyThere { path: path.to_owned() });
        }
        let sidecar_error = match identity::write_sidecar(&sidecar, id, importer) {
            Ok(true) => None,
            Ok(false) => Some(IdentityError::SidecarWaiting { path: sidecar.clone() }),
            Err(error) => Some(error),
        };
        if let Some(error) = sidecar_error {
            // Left, it'd be in the way of the next try. Anyone's edit since stays.
            if fs::read(path).is_ok_and(|now| now == bytes) {
                let _ = fs::remove_file(path);
            }
            return Err(error.into());
        }
        self.note(sidecar, id);
        Ok(id)
    }

    fn insert_file(
        &mut self,
        id: AssetId,
        path: &Path,
        importer: Option<&'static str>,
        document: Box<dyn FileDocument>,
    ) {
        let open = OpenFile {
            path: path.to_owned(),
            importer,
            document,
            conflict: None,
            base_unknown: false,
            recovery: Recovery::None,
            pending_moves: BTreeSet::new(),
            gone: false,
            duplicated: false,
            stamp: None,
        };
        self.files.insert(id, open);
    }

    /// The IDs open, in order.
    pub fn ids(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.files.keys().copied()
    }

    /// A text document, whatever its kind. `None` for a binary one.
    #[must_use]
    pub fn any(&self, id: AssetId) -> Option<&dyn AnyDocument> {
        self.files.get(&id).and_then(|file| file.document.as_text())
    }

    /// A text document, whatever its kind, to edit.
    pub fn any_mut(&mut self, id: AssetId) -> Option<&mut (dyn AnyDocument + 'static)> {
        self.files.get_mut(&id).and_then(|file| file.document.as_text_mut())
    }

    /// A document, text or binary, as a file: its bytes, whether they're saved, and its history.
    #[must_use]
    pub fn file(&self, id: AssetId) -> Option<&dyn FileDocument> {
        self.files.get(&id).map(|file| file.document.as_ref())
    }

    /// Lets go of `id`'s redo if a step in it is older than `step` ([`Document::forget_redo_before`]).
    pub fn forget_redo_before(&mut self, id: AssetId, step: StepId) {
        if let Some(file) = self.files.get_mut(&id) {
            file.document.forget_redo_before(step);
        }
    }

    /// A binary document (M6 T13a). `None` if it's a text.
    #[must_use]
    pub fn binary(&self, id: AssetId) -> Option<&BinaryDocument> {
        self.files.get(&id)?.document.as_any().downcast_ref()
    }

    /// A binary document, to edit: its writes are steps of its own, as [`Self::any_mut`]'s are, where
    /// [`Self::edit_binary`]'s join the set's gesture.
    pub fn binary_mut(&mut self, id: AssetId) -> Option<&mut BinaryDocument> {
        self.files.get_mut(&id)?.document.as_any_mut().downcast_mut()
    }

    /// A document of a kind. `None` if it's another kind.
    #[must_use]
    pub fn get<T: 'static>(&self, id: AssetId) -> Option<&Document<T>> {
        self.any(id)?.as_any().downcast_ref()
    }

    /// A document of a kind, to edit. `None` if it's another kind.
    pub fn get_mut<T: 'static>(&mut self, id: AssetId) -> Option<&mut Document<T>> {
        self.any_mut(id)?.as_any_mut().downcast_mut()
    }

    /// Where it is now.
    #[must_use]
    pub fn path(&self, id: AssetId) -> Option<&Path> {
        self.files.get(&id).map(|file| file.path.as_path())
    }

    /// Whether its bytes differ from those of the last save or take.
    #[must_use]
    pub fn is_dirty(&self, id: AssetId) -> bool {
        self.files.get(&id).is_some_and(|file| file.document.is_dirty())
    }

    /// The documents with unsaved bytes, in ID order.
    #[must_use]
    pub fn dirty(&self) -> Vec<AssetId> {
        self.files.iter().filter(|(_, file)| file.document.is_dirty()).map(|(id, _)| *id).collect()
    }

    /// What the file says, if it changed on disk and that's waiting to be settled.
    #[must_use]
    pub fn conflict(&self, id: AssetId) -> Option<&[u8]> {
        self.files.get(&id)?.conflict.as_deref()
    }

    /// Checks identity, file conflicts and binary layout without writing. A missing sidecar can be restored.
    /// As with [`Self::save`], any UTF-8 text can be saved, including a parse error restored by undo.
    /// A group save checks every member before the first write (M6 T8b). A gesture ends, and what's
    /// on disk is settled, so a change under edits is the conflict a save would have recorded, for the author to
    /// settle, and one under no edits is taken. A document with no edits saves as it is.
    pub fn can_save(&mut self, id: AssetId) -> Result<(), SetError> {
        self.check_layer_moves(id)?;
        if self.gesture.is_some() {
            self.end_gesture();
        }
        self.relocate(id);
        let file = self.files.get_mut(&id).ok_or(SetError::NotOpen(id))?;
        file.document.end_gesture();
        let path = file.path.clone();
        if file.document.is_dirty() {
            file.document.check().map_err(|why| SetError::DoesNotRead { path: path.clone(), why })?;
        }
        match fs::read(&path) {
            Ok(on_disk) => settle(id, file, on_disk, None),
            Err(source) if source.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(SetError::Io { path, source }),
        }
        if file.conflict.is_some() {
            return Err(SetError::ChangedOnDisk { path });
        }
        identity::check_sidecar(&identity::sidecar_path(&path), id)?;
        Ok(())
    }

    /// Looks at every file, each read whole. A file mid-gesture waits, and so does one that's unreadable or not
    /// text just now. A save looks harder.
    pub fn refresh(&mut self) -> Vec<Noticed> {
        self.look_at_files(true)
    }

    /// Looks at every file as [`Self::refresh`] does, but reads one whole only if its length or modified time
    /// moved since a look last read it, or no look has (M6 T12b): what a timer calls often, with a
    /// [`Self::refresh`] at a slower pace for a write that moved neither (a file system whose times are coarse).
    /// A file that's gone is noticed as [`Self::refresh`] notices it.
    pub fn refresh_moved(&mut self) -> Vec<Noticed> {
        self.look_at_files(false)
    }

    /// How many times a look at the files has read an open file whole: [`DocumentStats::reads`].
    #[must_use]
    pub const fn reads(&self) -> u64 {
        self.reads
    }

    fn look_at_files(&mut self, whole: bool) -> Vec<Noticed> {
        let mut noticed = Vec::new();
        let mut looked = false;
        for (id, file) in &mut self.files {
            if file.document.in_gesture() {
                continue;
            }
            // Taken before the read, so a write between the two moves it again and the next look reads that.
            let mut stamp = fs::metadata(&file.path).ok().map(|metadata| Stamp::of(&metadata));
            if !whole && stamp.is_some() && stamp == file.stamp {
                continue;
            }
            let read = fs::read(&file.path);
            // What's there may be another file, given this one's name once this one was renamed.
            let lost = read.is_ok() && name_lost(&file.path, *id);
            let on_disk = match read {
                Ok(on_disk) if !lost => on_disk,
                Err(error) if error.kind() != io::ErrorKind::NotFound => continue,
                read => {
                    // Once when it goes, since it's most likely a rename just now. After that, the
                    // timer's looks will find it, and a file that stays gone costs no walk a second. Nor does one
                    // whose sidecar isn't its own and whose ID is nowhere: only a look that still has it there is
                    // old.
                    let old = if lost {
                        self.sidecars.source_of(*id).is_some_and(|at| name_lost(&at, *id))
                    } else {
                        !file.gone
                    };
                    if !looked && old {
                        looked = true;
                        self.scans += 1;
                        if let Ok(sidecars) = Sidecars::scan(&self.roots) {
                            install(&mut self.sidecars, &mut self.look_changes, sidecars);
                        }
                    }
                    match (self.sidecars.source_of(*id).filter(|at| !name_lost(at, *id)), read) {
                        (Some(now), _) => {
                            let from = std::mem::replace(&mut file.path, now.clone());
                            noticed.push(Noticed::Moved { id: *id, from, to: now });
                            file.gone = false;
                            // Its stamp is the file's where it is now, so the next look doesn't read it again.
                            stamp = fs::metadata(&file.path).ok().map(|metadata| Stamp::of(&metadata));
                            match fs::read(&file.path) {
                                Ok(on_disk) => on_disk,
                                Err(_) => continue,
                            }
                        }
                        // It's where it was: a save puts back a sidecar that's gone, and refuses another's.
                        (None, Ok(on_disk)) => on_disk,
                        (None, Err(_)) => {
                            if !file.gone {
                                noticed.push(Noticed::Gone { id: *id });
                            }
                            file.gone = true;
                            // A file put back as it was (its length and time too) is read at the next look.
                            file.stamp = None;
                            continue;
                        }
                    }
                }
            };
            file.gone = false;
            self.reads += 1;
            // Bytes it knows settle without a reading: a binary kind's check may read the whole file, and a look
            // reads every file open.
            let known = on_disk == file.document.disk() || on_disk == file.document.bytes();
            if !known && !file.document.reads(&on_disk) {
                // Not taken, so not stamped: the next look reads it again, whatever its stamp.
                file.stamp = None;
                continue;
            }
            file.stamp = stamp;
            settle(*id, file, on_disk, Some(&mut noticed));
        }
        noticed
    }

    /// Writes its bytes if it holds edits, in one step, so a watcher or a crash never sees half a file. A file
    /// with nothing to save isn't touched. One changed on disk since it was read is refused, whatever it
    /// changed to, and one that can't be read is too, since there's no telling what would be lost. One that's
    /// gone, or whose sidecar isn't beside it, is looked for by its ID, and if a gone one isn't anywhere it's
    /// written again, edits or none, since nothing would be lost and this is the only copy. A document that's a
    /// link stays one: the file it leads to is what's replaced. A sidecar that's gone comes back with the ID it
    /// held, since the next cook would otherwise make a new one. A binary document whose bytes its layout no
    /// longer passes isn't written at all.
    pub fn save(&mut self, id: AssetId) -> Result<(), SetError> {
        self.check_layer_moves(id)?;
        // A save ends a gesture, the set's too: what follows is a step of its own.
        if self.gesture.is_some() {
            self.end_gesture();
        }
        self.relocate(id);
        let file = self.files.get_mut(&id).ok_or(SetError::NotOpen(id))?;
        file.document.end_gesture();
        let path = file.path.clone();
        let io_error = |source| SetError::Io { path: path.clone(), source };
        let target = where_written(&path);
        let gone = fs::metadata(&path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        let write = gone || file.document.is_dirty();
        if write {
            file.document.check().map_err(|why| SetError::DoesNotRead { path: path.clone(), why })?;
        }
        let replacement = write
            .then(|| Temporary::beside_bytes(&target, file.document.bytes()))
            .transpose()
            .map_err(io_error)?;
        // Identity work precedes the last source comparison, keeping sidecar IO out of the final
        // compare/rename window. Source conflicts and IO still take precedence in the diagnostic.
        let identity = identity::ensure_sidecar(&identity::sidecar_path(&path), id, file.importer);
        // As late as it can be, with the new text already written beside it. What's left is the moment
        // before the rename, where another save lands and loses to this one whole.
        let there = match fs::read(&path) {
            Ok(on_disk) => {
                settle(id, file, on_disk, None);
                true
            }
            Err(source) if source.kind() == io::ErrorKind::NotFound => false,
            Err(source) => return Err(io_error(source)),
        };
        if file.conflict.is_some() {
            return Err(SetError::ChangedOnDisk { path });
        }
        identity?;
        if let Some(replacement) = replacement
            && (!there || file.document.is_dirty())
        {
            replacement.replace(&target).map_err(io_error)?;
            file.document.mark_saved();
            file.base_unknown = false;
            file.gone = false;
        } else if !file.pending_moves.is_empty() {
            // A clean layer can hold both halves of a pass through it. Undo must cross
            // the same save point here as at either end, even though no bytes changed.
            file.document.mark_saved();
        }
        file.pending_moves.clear();
        file.recovery = Recovery::None;
        Ok(())
    }

    /// Finds a file that's gone, or whose sidecar isn't beside it, by its ID.
    fn relocate(&mut self, id: AssetId) {
        let Some(file) = self.files.get_mut(&id) else { return };
        if fs::symlink_metadata(&file.path).is_ok() && !name_lost(&file.path, id) {
            return;
        }
        self.scans += 1;
        if let Ok(sidecars) = Sidecars::scan(&self.roots) {
            install(&mut self.sidecars, &mut self.look_changes, sidecars);
        }
        if let Some(now) = self.sidecars.source_of(id) {
            file.path = now;
        }
    }

    /// Saves each document with unsaved bytes, in ID order, and says what failed. One failing stops no other.
    pub fn save_all(&mut self) -> Vec<(AssetId, SetError)> {
        let mut failed = Vec::new();
        let saves: Vec<_> = self.ids().filter(|id| self.is_dirty(*id) || self.bridges_moves(*id)).collect();
        for id in saves {
            if let Err(error) = self.save(id) {
                failed.push((id, error));
            }
        }
        failed
    }

    /// Settles a conflict by taking the file's bytes, as an edit undo can take back. Bytes the document can't take
    /// (not text, or for a binary document not one of its kind) and one side of a layer move wait: `false`.
    pub fn take_disk(&mut self, id: AssetId) -> bool {
        if !self.layer_moves(id).is_empty() {
            return false;
        }
        let Some(file) = self.files.get_mut(&id) else { return false };
        let Some(on_disk) = file.conflict.take() else { return false };
        let label = if file.document.as_text().is_some() {
            "took the file's text from disk"
        } else {
            "took the file's bytes from disk"
        };
        let pending = file.pending_recovery();
        match file.document.take_disk(label, on_disk) {
            Ok(()) => {
                file.base_unknown = false;
                if pending {
                    file.recovery = file.document.undo_id().map_or(Recovery::None, Recovery::Taken);
                }
                true
            }
            Err(on_disk) => {
                file.conflict = Some(on_disk);
                false
            }
        }
    }

    /// Settles a conflict by keeping the text here: the next save overwrites the file.
    pub fn keep_mine(&mut self, id: AssetId) -> bool {
        let Some(file) = self.files.get_mut(&id) else { return false };
        let Some(on_disk) = file.conflict.take() else { return false };
        file.document.keep_mine(on_disk);
        file.base_unknown = false;
        true
    }

    /// Try a rebase before it could replace the only copy of recovered edits or split a layer move.
    /// Ordinary edits retain the partial replay of [`Self::rebase`].
    #[must_use]
    pub fn preview_protected_rebase(&self, id: AssetId) -> Option<Rebased> {
        let file = self.files.get(&id)?;
        if !file.pending_recovery() && self.layer_moves(id).is_empty() {
            return None;
        }
        let disk = std::str::from_utf8(file.conflict.as_deref()?).ok()?;
        Some(file.document.as_text()?.preview_rebase(disk))
    }

    /// Settles a conflict by taking the file's text and laying the unsaved edits on top of it again, by path.
    /// `None` if there's no conflict, or the bytes aren't text, or it's a binary document: a stroke's bytes mean
    /// what they do only beside those it was painted against, so none is laid by range on a file that moved on, and
    /// its conflict is settled by taking the file or keeping its own bytes.
    pub fn rebase(&mut self, id: AssetId) -> Option<Rebased> {
        let moves = self.layer_moves(id);
        let file = self.files.get_mut(&id)?;
        file.document.as_text()?;
        let on_disk = file.conflict.take()?;
        let document = file.document.as_text_mut().expect("a text, just now");
        match String::from_utf8(on_disk) {
            Ok(on_disk) => {
                file.base_unknown = false;
                let rebased = document.rebase_on_disk(on_disk);
                if rebased.refused.is_empty() {
                    self.rebind_layer_moves(id, &moves, |at| rebased.steps.get(at).copied().flatten());
                }
                Some(rebased)
            }
            Err(error) => {
                file.conflict = Some(error.into_bytes());
                None
            }
        }
    }

    /// Opens a journal's entry as the document it was: its text over the bytes its edits were made over, those
    /// edits its undo, and so dirty. A document open here with no edits gives way to it. Then the file is
    /// looked at as [`Self::refresh`] looks: one that moved on since the entry's edits began is a
    /// [`Noticed::Conflict`], settled by taking the file, laying the edits back on it ([`Self::rebase`]) or
    /// keeping the entry's text; one holding the entry's text already is clean; and one that's gone is
    /// looked for by its ID. Nothing here writes a source.
    pub fn recover<T>(
        &mut self,
        entry: &JournalEntry,
        schema: Schema<T>,
        registry: Arc<TypeRegistry>,
    ) -> Result<Vec<Noticed>, SetError>
    where
        T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
    {
        let refuse = |why: String| SetError::Journal { path: entry.path.clone(), why };
        // Text kept over a file that isn't UTF-8 text (`keep_mine` over `Conflict::NotText`) holds what its edits
        // were made over only as a lossy text, whose hash is never the file's: that base is unknown, as a binary
        // document's is once its file moved on, and the file's bytes stand for it below if they're still those.
        let base = match (entry.base(), &entry.unsaved) {
            (Ok(base), _) => Some(base.into_bytes()),
            (Err(_), Unsaved::Over(_)) => {
                entry.check_text().map_err(refuse)?;
                None
            }
            (Err(why), _) => return Err(refuse(why)),
        };
        let id = entry.id;
        if let Some(open) = self.files.get(&id)
            && (open.document.is_dirty() || self.bridges_moves(id))
        {
            return Err(SetError::OpenWithEdits { path: open.path.clone() });
        }
        let mut noticed = Vec::new();
        let path = match self.files.get(&id) {
            Some(open) => open.path.clone(),
            None => self.whereabouts(id, &entry.path, &mut noticed),
        };
        let steps = match &entry.unsaved {
            Unsaved::Steps(steps) => Some(steps.clone()),
            Unsaved::Over(_) => None,
            Unsaved::Bytes(_) => {
                return Err(refuse("it's a binary document's entry, not a text's".to_owned()));
            }
        };
        // An unknown base is the file's bytes if it still holds what the entry's edits began on: then the text
        // comes back unsaved over them. Otherwise it stays unknown, and whatever the file holds is a conflict.
        let base = base.or_else(|| began_on(&path, entry));
        let known = base.is_some();
        let document =
            Document::recovered(entry.text.clone(), schema, registry, base.unwrap_or_default(), steps);
        self.restore_layer_moves(entry, &document.unsaved_ids()).map_err(refuse)?;
        self.insert_file(id, &path, schema.importer, Box::new(document));
        let file = self.files.get_mut(&id).expect("just inserted");
        file.pending_moves.extend(entry.moves.iter().map(|movement| movement.key));
        Ok(self.settle_recovered(id, noticed, known))
    }

    /// Opens a journal's entry of a binary document as the document it was (M6 T13a), from `bytes`, the entry's,
    /// which [`crate::journal::Offer::bytes`] reads from beside it. A file that still holds what its edits began on
    /// is what undo walks back to, in one step; one that has moved on since is a [`Noticed::Conflict`], settled by
    /// taking the file or keeping the entry's bytes, as nothing is laid back by range; one that holds the entry's
    /// bytes already is clean; and one that's gone is looked for by its ID. Nothing here writes a source.
    pub fn recover_binary(
        &mut self,
        entry: &JournalEntry,
        bytes: Vec<u8>,
        kind: &'static BinaryKind,
    ) -> Result<Vec<Noticed>, SetError> {
        let refuse = |why: String| SetError::Journal { path: entry.path.clone(), why };
        let Unsaved::Bytes(hash) = &entry.unsaved else {
            return Err(refuse("it's a text's entry, not a binary document's".to_owned()));
        };
        if !kind.names(&entry.path) {
            return Err(refuse(format!("its file isn't a {}, whose names end {}", kind.name, kind.suffix)));
        }
        if journal::hash_of(&bytes) != *hash {
            return Err(refuse("its bytes don't have the hash it holds".to_owned()));
        }
        kind.layout
            .check(&bytes)
            .map_err(|why| refuse(format!("its bytes aren't a {}: {why}", kind.name)))?;
        let id = entry.id;
        if let Some(open) = self.files.get(&id)
            && open.document.is_dirty()
        {
            return Err(SetError::OpenWithEdits { path: open.path.clone() });
        }
        let mut noticed = Vec::new();
        let path = match self.files.get(&id) {
            Some(open) => open.path.clone(),
            None => self.whereabouts(id, &entry.path, &mut noticed),
        };
        // What its edits began on is the file's bytes, if the file still holds them; otherwise those are gone, and
        // whatever the file holds is a conflict.
        let base = began_on(&path, entry);
        let known = base.is_some();
        let document = BinaryDocument::recovered(kind, bytes, base);
        self.insert_file(id, &path, kind.importer, Box::new(document));
        Ok(self.settle_recovered(id, noticed, known))
    }

    /// Looks at a recovered document's file, as [`Self::refresh`] looks. `known`: whether its `disk` is what the
    /// entry's edits began on ([`OpenFile::base_unknown`]).
    fn settle_recovered(&mut self, id: AssetId, mut noticed: Vec<Noticed>, known: bool) -> Vec<Noticed> {
        let file = self.files.get_mut(&id).expect("it's just gone in");
        file.base_unknown = !known;
        match fs::read(&file.path) {
            Ok(on_disk) => settle(id, file, on_disk, Some(&mut noticed)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                file.gone = true;
                noticed.push(Noticed::Gone { id });
            }
            // Unreadable just now: the next look, or a save, says what it holds.
            Err(_) => {}
        }
        // A clean intermediate is itself a recovery. Script cleanup must still keep it if a
        // later command changes its bytes before the other participants arrive.
        file.recovery = if file.document.is_dirty() || !file.pending_moves.is_empty() {
            Recovery::Pending
        } else {
            Recovery::None
        };
        noticed
    }

    pub(crate) fn pending_recovery(&self, id: AssetId) -> bool {
        self.files.get(&id).is_some_and(OpenFile::pending_recovery)
    }

    /// Where the file with this ID is now: where it was, if its sidecar there still says so, or where a look
    /// finds its sidecar. Neither, and it's where it was, gone or someone else's: a save checks its sidecar.
    fn whereabouts(&mut self, id: AssetId, was: &Path, noticed: &mut Vec<Noticed>) -> PathBuf {
        let sidecar = identity::sidecar_path(was);
        if identity::read_id(&sidecar).is_ok_and(|there| there == id) {
            self.note(sidecar, id);
            return was.to_owned();
        }
        if self.look().is_ok()
            && let Some(now) = self.sidecars.source_of(id)
        {
            noticed.push(Noticed::Moved { id, from: was.to_owned(), to: now.clone() });
            return now;
        }
        was.to_owned()
    }

    /// The journal's entry for a document with unsaved bytes or steps linking pending layer moves. A binary
    /// document's names its bytes by their hash, and the journal writes them beside it.
    #[must_use]
    pub fn journal_entry(&self, id: AssetId) -> Option<JournalEntry> {
        let file = self.files.get(&id)?;
        let document = &file.document;
        if !document.is_dirty() && !self.bridges_moves(id) {
            return None;
        }
        let path = file.path.clone();
        let mut entry = match document.as_text() {
            Some(text) => JournalEntry::new(id, path, text.disk(), text.text().to_owned(), text.unsaved()),
            None => JournalEntry::binary(id, path, document.disk(), document.bytes()),
        };
        // What its edits began on is still unknown: its `disk` is no bytes the file held, so the entry names no
        // hash, which no file has, and the next recovery takes it as unknown again, a conflict with whatever the
        // file then holds.
        if file.base_unknown {
            entry.disk = String::new();
        }
        entry.moves = self.layer_moves(id);
        if entry.moves.iter().any(|movement| !movement.saved.is_empty()) {
            entry.version = journal::PARTIAL_MOVE_VERSION;
        } else if !entry.moves.is_empty() {
            entry.version = journal::LAYER_MOVE_VERSION;
        }
        Some(entry)
    }

    /// Moves a document and its sidecar together, so it keeps its ID, and leaves what's being edited alone. It
    /// refuses a place anything's at, either's name. If the second move fails, the first is moved back.
    /// A failed rollback reports both failures and the remaining paths in [`SetError::MoveIncomplete`].
    /// No-replace moves require hard links in the same filesystem; a failed source unlink can leave
    /// both names, with the IO error returned and existing files preserved.
    pub fn move_to(&mut self, id: AssetId, to: &Path) -> Result<(), SetError> {
        let file = self.files.get_mut(&id).ok_or(SetError::NotOpen(id))?;
        // Moving the names does not end this document's part of a set gesture.
        identity::check_sidecar(&identity::sidecar_path(&file.path), id)?;
        move_pair(&file.path, to, disk::move_whole)?;
        file.path = to.to_owned();
        // The move is complete. Discard the obsolete index even if a root can't be
        // scanned, and include the new name even when it is outside those roots.
        if self.look().is_err() {
            self.install(Sidecars::default());
        }
        self.note(identity::sidecar_path(to), id);
        Ok(())
    }

    /// Takes back a creation (M6 T21). The original sidecar bytes are reproducible from the immutable
    /// ID and importer passed to `create_file`. Stage both names before unlinking either, so a failure
    /// moving the sidecar restores the source and never replaces an intervening file.
    pub fn delete(&mut self, id: AssetId) -> Result<(), SetError> {
        let file = self.files.get(&id).ok_or(SetError::NotOpen(id))?;
        let path = &file.path;
        let deleted = path.clone();
        let meta = identity::sidecar_text(id, file.importer);
        let verify = |source: &Path| {
            for (path, expected) in [
                (source.to_owned(), file.document.bytes()),
                (identity::sidecar_path(source), meta.as_bytes()),
            ] {
                let bytes = fs::read(&path).map_err(|source| SetError::Io { path: path.clone(), source })?;
                if bytes != expected {
                    return Err(SetError::ChangedOnDisk { path });
                }
            }
            Ok(())
        };
        verify(path)?;
        let staged = path.with_file_name(format!(".sapphire-delete-{}", identity::new_id()?));
        move_pair(path, &staged, disk::move_whole)?;
        if let Err(error) = verify(&staged) {
            move_pair(&staged, path, disk::move_whole)?;
            return Err(error);
        }
        let sidecar = identity::sidecar_path(&staged);
        if let Err(source) = fs::remove_file(&sidecar) {
            move_pair(&staged, path, disk::move_whole)?;
            return Err(SetError::Io { path: sidecar, source });
        }
        if let Err(source) = fs::remove_file(&staged) {
            // Restore the original sidecar without replacing anyone else's file, then put both back.
            if !disk::create_whole(&sidecar, meta.as_bytes())
                .map_err(|source| SetError::Io { path: sidecar.clone(), source })?
            {
                return Err(SetError::AlreadyThere { path: sidecar });
            }
            move_pair(&staged, path, disk::move_whole)?;
            return Err(SetError::Io { path: staged, source });
        }
        self.close(id);
        // The delete is done, whether or not the roots can be looked at: a look that fails leaves the last one
        // standing, without this file.
        if self.look().is_err() && Arc::make_mut(&mut self.sidecars).forget(&deleted) {
            self.look_changes += 1;
        }
        Ok(())
    }

    /// Stops holding it. What wasn't saved is dropped, so a caller asks first.
    pub fn close(&mut self, id: AssetId) -> bool {
        let closed = self.files.remove(&id).is_some();
        self.prune_steps();
        closed
    }

    /// What the open documents cost.
    #[must_use]
    pub fn stats(&self) -> DocumentStats {
        let mut stats = DocumentStats {
            open: self.files.len(),
            scans: self.scans,
            reads: self.reads,
            set_steps: self.set_steps().len(),
            ..DocumentStats::default()
        };
        for file in self.files.values() {
            let (history_bytes, steps) = file.document.history();
            stats.dirty += usize::from(file.document.is_dirty());
            stats.conflicts += usize::from(file.conflict.is_some());
            stats.steps += steps;
            stats.history_bytes += history_bytes;
            stats.forgotten += file.document.forgotten();
            stats.bytes += file.document.bytes().len();
        }
        stats
    }
}

/// Two no-replace moves, with an explicit recovery diagnostic if the second move and rollback fail.
fn move_pair(
    from: &Path,
    to: &Path,
    mut move_file: impl FnMut(&Path, &Path) -> io::Result<bool>,
) -> Result<(), SetError> {
    let (sidecar_from, sidecar_to) = (identity::sidecar_path(from), identity::sidecar_path(to));
    if fs::symlink_metadata(&sidecar_to).is_ok() {
        return Err(SetError::AlreadyThere { path: sidecar_to });
    }
    let io_error = |path: &Path, source| SetError::Io { path: path.to_owned(), source };
    if !move_file(from, to).map_err(|source| io_error(from, source))? {
        return Err(SetError::AlreadyThere { path: to.to_owned() });
    }
    let why = match move_file(&sidecar_from, &sidecar_to) {
        Ok(true) => return Ok(()),
        Ok(false) => SetError::AlreadyThere { path: sidecar_to },
        Err(source) => io_error(&sidecar_from, source),
    };
    let rollback = match move_file(to, from) {
        Ok(true) => return Err(why),
        Ok(false) => "the original source name is occupied".to_owned(),
        Err(error) => error.to_string(),
    };
    Err(SetError::MoveIncomplete { from: from.to_owned(), to: to.to_owned(), why: why.to_string(), rollback })
}

/// What the bytes on disk mean for a document: nothing if they're what it knew; clean, if they're what it
/// holds, since they were saved elsewhere; a conflict if there's something here to lose; and otherwise an edit
/// undo can take back. `noticed` is `None` for a save, which reports by failing.
fn settle(id: AssetId, file: &mut OpenFile, on_disk: Vec<u8>, noticed: Option<&mut Vec<Noticed>>) {
    if on_disk == file.document.disk() && !file.base_unknown {
        file.conflict = None;
    } else if on_disk == file.document.bytes() {
        file.document.mark_saved();
        file.pending_moves.clear();
        file.recovery = Recovery::None;
        file.conflict = None;
        file.base_unknown = false;
    } else if file.document.is_dirty() {
        let new = file.conflict.as_deref() != Some(on_disk.as_slice());
        file.conflict = Some(on_disk);
        if let (true, Some(noticed)) = (new, noticed) {
            noticed.push(Noticed::Conflict { id });
        }
    } else {
        match file.document.take_disk("the file changed on disk", on_disk) {
            Ok(()) => {
                file.conflict = None;
                file.base_unknown = false;
                if let Some(noticed) = noticed {
                    noticed.push(Noticed::Taken { id });
                }
            }
            Err(on_disk) => file.conflict = Some(on_disk),
        }
    }
}

/// The file a write of `path` is to replace: where it leads if it's a link, whether or not that's there.
fn where_written(path: &Path) -> PathBuf {
    if let Ok(target) = fs::canonicalize(path) {
        return target;
    }
    let mut target = path.to_owned();
    // More links than any system follows, so a loop of them ends.
    for _ in 0..64 {
        let Ok(to) = fs::read_link(&target) else { break };
        target = target.parent().map_or_else(|| to.clone(), |folder| folder.join(&to));
    }
    target
}

/// Whether the sidecar beside `path` is gone or holds another ID than `id`, as it does once the document was renamed
/// and another file given its name. One that doesn't read says nothing.
fn name_lost(path: &Path, id: AssetId) -> bool {
    match identity::read_id(&identity::sidecar_path(path)) {
        Ok(held) => held != id,
        Err(IdentityError::Io { source, .. }) => source.kind() == io::ErrorKind::NotFound,
        Err(_) => false,
    }
}

/// The file's bytes, if they're still what a journal's entry's edits began on.
fn began_on(path: &Path, entry: &JournalEntry) -> Option<Vec<u8>> {
    fs::read(path).ok().filter(|on_disk| journal::hash_of(on_disk) == entry.disk)
}

#[cfg(test)]
mod move_tests {
    use super::*;

    #[test]
    fn a_rollback_conflict_is_reported_without_overwriting_its_new_source() {
        let root =
            std::env::temp_dir().join(format!("sapphire_document_move_rollback_{}", std::process::id()));
        fs::create_dir_all(&root).expect("directory");
        let from = root.join("source.ron");
        let to = root.join("destination.ron");
        let sidecar = identity::sidecar_path(&from);
        fs::write(&from, "original").expect("source");
        fs::write(&sidecar, "identity").expect("sidecar");
        let result = move_pair(&from, &to, |source, destination| {
            if source == sidecar {
                fs::write(&from, "concurrent winner").expect("new file at original name");
                Err(io::Error::other("sidecar move failed"))
            } else {
                disk::move_whole(source, destination)
            }
        });
        let error = result.expect_err("rollback must refuse a conflicting file");
        assert!(matches!(error, SetError::MoveIncomplete { .. }));
        assert!(error.to_string().contains("sidecar move failed"));
        assert!(error.to_string().contains("original source name is occupied"));
        assert_eq!(fs::read_to_string(&from).expect("winner"), "concurrent winner");
        assert_eq!(fs::read_to_string(&to).expect("moved source"), "original");
        assert_eq!(fs::read_to_string(&sidecar).expect("sidecar"), "identity");
        fs::remove_dir_all(root).expect("clean test files");
    }
}
