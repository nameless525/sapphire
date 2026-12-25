//! A document open in an editor: its text, what the text says, and every edit as a [`ChangeRecord`].
//!
//! The text is the document. An edit is planned against it ([`RonPatch`]), and lands only if the new text,
//! read by the document's own parser, equals the value the edit was to make; or else the text is as it was.
//! Undo gives back the bytes a record took, so an undo is byte-for-byte whatever the file spelled.
//!
//! The file on disk is a person's too. [`Document::take_disk`] takes what they saved, as a step undo can
//! take back. [`Document::rebase_on_disk`] also lays unsaved records on top of it again by path: each lands
//! if what it was changing still says what it said, and is refused by name if not. It's told what the file
//! holds, and [`crate::set::DocumentSet`] does the looking.
//!
//! History is capped by the bytes it holds ([`HISTORY_LIMIT`]). Past the cap the oldest steps go, whole, and
//! the nearest undo (or, with no undo, the next redo) always stays, however large. What that leaves is a document that can't undo as far back as it
//! was, and says so ([`Document::why_no_undo`]): its text and its dirtiness are as they were, since dirty is
//! the bytes and never the history. A rebase that can no longer find the last save says [`Rebased::beneath`].
//!
//! Each step has a [`StepId`] of its own for as long as the document holds it, in undo or redo, which is how a
//! [`crate::set::SetStep`] names the steps it's made of in each document it touched.

use bevy_reflect::{
    FromReflect, GetTypeRegistration, PartialReflect, Reflect, ReflectFromReflect, ReflectMut, ReflectRef,
    TypeInfo, TypeRegistry, Typed,
};
use std::sync::{Arc, OnceLock};

use crate::blank;
use crate::kinds::Schema;
use crate::layout::{self, Splice};
use crate::patch::RonPatch;
use crate::path::{PropertyPath, Step};
use crate::record::{Absorbed, Change, ChangeRecord, Guard, HistoryStep, Op, absorb};
use crate::spans::{self, Part};
use crate::text::{self, Node};
use crate::walk::{self, NoSuchPath, Property};
use crate::write::{self, ValueTextError};

/// What a document's undo and redo may hold, in bytes ([`HistoryStep::bytes`]), before the oldest steps go.
/// A drag holds about a kilobyte however long it runs, so this is several thousand edits of the largest file
/// there is. A whole-file take counts both the removed and inserted bytes.
pub const HISTORY_LIMIT: usize = 16 * 1024 * 1024;

/// Which step of a document's history: unique among every step any document has held in this process, so a
/// document closed and opened again never has one a set step named before, and the same whether the step is in
/// undo or redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StepId(u64);

/// The next [`StepId`].
static NEXT_STEP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl StepId {
    /// An ID no step of any document, text or binary, has had in this process.
    pub(crate) fn next() -> Self {
        Self(NEXT_STEP.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

/// The next revision any document takes, by opening or by a change of its bytes: unique in this process, so a
/// document closed and opened again, or recovered in place, never repeats one an older text had.
static NEXT_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A revision of its own, from [`NEXT_REVISION`].
pub(crate) fn next_revision() -> u64 {
    NEXT_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Where a text's unsaved history stands short of a gesture under way (M6 T12f): the save's place in undo, how many
/// steps undo holds and the newest's ID. While it's the same, a gesture under way is the only thing that can have
/// changed what's unsaved, so the journal appends that gesture's step to its entry rather than writing it whole
/// ([`crate::journal`]). A step's ID is new to the process, so an undo and a new step leave a different mark, and so
/// does the cap letting the oldest go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsavedMark {
    /// A fresh history can have the same depths and no steps, even over different bytes.
    opened: u64,
    saved: usize,
    steps: usize,
    newest: Option<StepId>,
}

impl UnsavedMark {
    /// How many steps past the save it holds: [`Document::unsaved`]'s, short of a gesture under way.
    #[must_use]
    pub const fn steps(&self) -> usize {
        self.steps - self.saved
    }
}

/// A step as history holds it.
#[derive(Clone, Debug)]
struct Held {
    id: StepId,
    step: HistoryStep,
}

impl Held {
    /// `step`, with an ID of its own.
    fn new(step: HistoryStep) -> Self {
        Self { id: StepId::next(), step }
    }
}

/// A document's bytes and its gesture's at one moment, for a [`crate::set::DocumentSet`] to take an edit of
/// several documents back to, inside a gesture: what [`Document::together`] keeps for one. A mark of one kind of
/// document takes nothing back of another.
#[derive(Clone, Debug)]
pub struct Mark(pub(crate) Marked);

impl Mark {
    /// The bytes it holds copied from its document: none of a text's (M6 T12d), and a binary stroke's runs as they
    /// were found and are now.
    #[must_use]
    pub fn bytes(&self) -> usize {
        match &self.0 {
            Marked::Text(_) => 0,
            Marked::Binary(mark) => mark.bytes(),
        }
    }
}

/// What a [`Mark`] holds, by the kind of document it's of.
#[derive(Clone, Debug)]
pub(crate) enum Marked {
    /// Where a text stood in the gesture under way (M6 T12d): the prefix identifier and how many changes it had
    /// logged, so taking it back undoes the changes logged since, to the text and the records, never a copy of
    /// either. `None` with no gesture under way, which takes nothing back.
    Text(Option<(u64, usize)>),
    /// A binary document's stroke ([`crate::binary`]).
    Binary(crate::binary::BinaryMark),
}

/// An edit that didn't land. The text is as it was.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Refused {
    /// The text can't be edited now: it doesn't read, or this crate can't find its way around it.
    #[error("the file can't be edited now: {0}")]
    ReadOnly(String),
    #[error(transparent)]
    NoSuchPath(#[from] NoSuchPath),
    /// The value doesn't fit what's at the path.
    #[error("that value doesn't fit `{path}`: {why}")]
    WrongType { path: String, why: String },
    /// The document's parser won't read the result: its rule, as it words it.
    #[error("the document refuses this: {0}")]
    Document(String),
    /// The result reads, and says something other than what the edit was to make. A bug here: it found the
    /// wrong bytes, and the check caught it.
    #[error("this edit of `{path}` read back as something else: left as it was")]
    Disagrees { path: String },
    /// A record can't be written as text.
    #[error(transparent)]
    Value(#[from] ValueTextError),
}

/// Why a text can't be edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadFailure {
    /// It isn't this kind of document: its parser's words. A person's edit in progress, most likely.
    Parse(String),
    /// It's a document, and the scan and the value disagree about it: a bug here, so it reads only.
    Scan(String),
}

impl ReadFailure {
    #[must_use]
    pub fn message(&self) -> &str {
        match self {
            Self::Parse(message) | Self::Scan(message) => message,
        }
    }
}

/// What an edit came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A record, now on the history.
    Changed,
    /// The property already held that value, so no byte moved and nothing was recorded.
    Unchanged,
}

/// What a text says, and where.
#[derive(Clone, Debug)]
struct Parsed<T> {
    version: Option<u32>,
    value: T,
    tree: Node,
    /// Whether the value equals itself, once a set in place has asked ([`Document::selfsame`]): not if it holds a
    /// NaN, which never agrees, so no set of the document is ever what its whole read makes.
    selfsame: Option<bool>,
}

/// A gesture in progress: edits that are to be one step of undo.
#[derive(Clone, Debug)]
struct Gesture {
    label: String,
    /// The text when it began: what its change is measured from, and what cancelling it goes back to.
    start: String,
    records: Vec<ChangeRecord>,
    /// Which gesture, and which of its logs, unique in this process: a [`Mark`] of another takes nothing back.
    serial: u64,
    /// Every change of the text since the outermost [`Document::together`] under way began, oldest first, with what
    /// it did to the records (M6 T12d): what a [`Mark`] is taken back along. Let go when that returns, so a drag of
    /// a thousand frames holds one frame's.
    logged: Vec<(u64, Change, Option<Absorbed>)>,
    /// How many [`Document::hold_log`]s are under way: the log is let go when the last of them is.
    held: usize,
}

impl Gesture {
    /// The empty prefix belongs to this log. A nonempty prefix ends at a unique text revision,
    /// even if a rollback and a new edit reused the same position in the log.
    fn prefix_id(&self, len: usize) -> u64 {
        if len == 0 { self.serial } else { self.logged[len - 1].0 }
    }
}

/// The next [`Gesture::serial`].
static NEXT_GESTURE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// A record that couldn't go on top of a file that changed under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedRecord {
    pub label: String,
    pub record: ChangeRecord,
    pub why: String,
}

/// What came of taking a file that changed on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rebased {
    /// The new undo step for each original step, in order. A spelling already on disk can
    /// replay successfully without making a step.
    pub steps: Vec<Option<StepId>>,
    /// Unsaved records that landed on the new text.
    pub kept: usize,
    /// Those that didn't.
    pub refused: Vec<RefusedRecord>,
    /// There were edits here history couldn't call unsaved, so none were laid back. They're in undo.
    pub beneath: bool,
}

/// A document open in an editor.
pub struct Document<T> {
    schema: Schema<T>,
    registry: Arc<TypeRegistry>,
    text: String,
    parsed: Result<Parsed<T>, ReadFailure>,
    /// Whether the schema permits reusing a previous read of the same bytes.
    deterministic: bool,
    /// One previous whole read, moved here on a checked edit. Never part of a step or a journal.
    previous: Option<Box<(String, Parsed<T>)>>,
    /// The value as it last read, once the text stops reading.
    last_good: Option<T>,
    /// What the file held when last read, written or settled. Its bytes, since a file can stop being text.
    disk: Vec<u8>,
    /// Exact comparison for this revision. Saving or taking the current bytes also resets it.
    dirty: OnceLock<bool>,
    undo: Vec<Held>,
    redo: Vec<Held>,
    /// How many steps of undo there were when `disk` was the text. `None` once that can't be got back to.
    saved_at: Option<usize>,
    gesture: Option<Gesture>,
    /// What undo and redo may hold.
    history_limit: usize,
    /// How many steps have gone past that, oldest first, since it opened.
    forgotten: usize,
    /// Its initial revision, for [`UnsavedMark`] across a close and reopen or a recovery.
    opened: u64,
    /// Which text it holds, unique in this process (from [`next_revision`]).
    revision: u64,
}

impl<T> Document<T>
where
    T: Reflect + FromReflect + Typed + GetTypeRegistration + Clone + PartialEq,
{
    /// Reads `text`. One that doesn't read opens all the same, and takes no edits until it does.
    #[must_use]
    pub fn open(text: String, schema: Schema<T>, registry: Arc<TypeRegistry>) -> Self {
        let parsed = read(&text, schema);
        let opened = next_revision();
        Self {
            schema,
            registry,
            disk: text.clone().into_bytes(),
            dirty: OnceLock::new(),
            text,
            parsed,
            deterministic: false,
            previous: None,
            undo: Vec::new(),
            redo: Vec::new(),
            saved_at: Some(0),
            gesture: None,
            last_good: None,
            history_limit: HISTORY_LIMIT,
            forgotten: 0,
            opened,
            revision: opened,
        }
    }

    /// Like [`Self::open`] for a schema whose parse always gives the same answer for the same
    /// bytes. An immediate undo or redo may reuse one previous successful read, including its
    /// value and spans. The cache limits the source buffer to 64 KiB. Its parsed value
    /// and spans may occupy more. Use [`Self::open`] if the parser consults changing state
    /// or the value can change through a shared reference.
    #[must_use]
    pub fn open_deterministic(text: String, schema: Schema<T>, registry: Arc<TypeRegistry>) -> Self {
        let mut document = Self::open(text, schema, registry);
        document.deterministic = true;
        document
    }

    /// A document as a journal kept it ([`crate::journal`]): `text` over `disk`, the bytes the file held, with
    /// `unsaved` the steps from the one to the other, oldest first. `None` when history couldn't say which
    /// edits weren't saved, so a rebase lays nothing back, as it wouldn't have before.
    pub(crate) fn recovered(
        text: String,
        schema: Schema<T>,
        registry: Arc<TypeRegistry>,
        disk: Vec<u8>,
        unsaved: Option<Vec<HistoryStep>>,
    ) -> Self {
        let mut document = Self::open(text, schema, registry);
        document.disk = disk;
        match unsaved {
            Some(steps) => {
                let held: Vec<Held> = steps.into_iter().map(Held::new).collect();
                document.undo = held;
            }
            None => document.saved_at = None,
        }
        document.forget_past_limit();
        document
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Which text it holds: a number no other text of any document in this process has had, taken anew by every
    /// change, so what's made from its value needs making again only when this has moved (M6 T9a's pick index),
    /// even across a close and an open, or a recovery, under the same ID. A [`keep_mine`](Self::keep_mine) takes
    /// one too: the text's the same, but what the journal keeps it unsaved against isn't.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// The text or what it stands against changed. Dirty is asked every frame, even for
    /// multi-megabyte documents. Compare their bytes at most once per revision.
    fn changed(&mut self) {
        self.revision = next_revision();
        self.dirty = OnceLock::new();
    }

    /// The schema version the text says it's written at, from the parse it holds: `None` if it doesn't read or
    /// says none (a document with no envelope).
    #[must_use]
    pub fn written_version(&self) -> Option<u32> {
        self.parsed.as_ref().ok()?.version
    }

    /// What the text says now, if it reads.
    #[must_use]
    pub fn value(&self) -> Option<&T> {
        self.parsed.as_ref().ok().map(|parsed| &parsed.value)
    }

    /// The value as it last read, for showing while the text doesn't.
    #[must_use]
    pub fn last_good(&self) -> Option<&T> {
        self.value().or(self.last_good.as_ref())
    }

    /// Why the text can't be edited, if it can't.
    #[must_use]
    pub fn failure(&self) -> Option<&ReadFailure> {
        self.parsed.as_ref().err()
    }

    /// What the document's own rules say of it. Nothing here stops on these: they're for showing.
    #[must_use]
    pub fn issues(&self) -> Vec<String> {
        self.value().map_or_else(Vec::new, self.schema.check)
    }

    /// Whether the bytes differ from those of the last save or take. Nothing else counts: an edit undone, or
    /// made and made back, leaves a document clean.
    #[must_use]
    pub fn is_dirty(&self) -> bool {
        *self.dirty.get_or_init(|| self.text.as_bytes() != self.disk)
    }

    /// Says the file now holds the text.
    pub fn mark_saved(&mut self) {
        self.end_gesture();
        self.disk = self.text.clone().into_bytes();
        self.dirty = OnceLock::from(false);
        self.saved_at = Some(self.undo.len());
    }

    /// The bytes the file held when last read, written or settled.
    #[must_use]
    pub fn disk(&self) -> &[u8] {
        &self.disk
    }

    /// What its completed undo and redo hold, in bytes and steps, which [`crate::set::DocumentStats`]
    /// adds up. An active gesture holds its starting text and records separately until it ends.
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

    /// Why undo has nothing left, if it's because the cap took it: what an editor says of an undo that did
    /// nothing, since from outside it would look as if this document had never been edited further back.
    #[must_use]
    pub fn why_no_undo(&self) -> Option<String> {
        (self.undo_label().is_none() && self.forgotten > 0).then(|| {
            format!(
                "nothing older to undo: the oldest {} {} let go to keep this document's history under {} KiB",
                self.forgotten,
                if self.forgotten == 1 { "edit was" } else { "edits were" },
                self.history_limit / 1024,
            )
        })
    }

    /// Sets the cap on completed history and lets go of what's now past it. The nearest undo step,
    /// or the next redo when there is no undo, stays even if it alone exceeds the cap.
    pub fn set_history_limit(&mut self, bytes: usize) {
        self.history_limit = bytes;
        if bytes < HISTORY_LIMIT {
            self.previous = None;
        }
        self.forget_past_limit();
    }

    /// Whether a gesture is in progress.
    #[must_use]
    pub const fn in_gesture(&self) -> bool {
        self.gesture.is_some()
    }

    /// Every property, written or left out.
    #[must_use]
    pub fn properties(&self) -> Vec<Property> {
        match &self.parsed {
            Ok(parsed) => walk::properties(parsed.value.as_partial_reflect(), body(&parsed.tree), &self.text),
            Err(_) => Vec::new(),
        }
    }

    /// The properties at `path` and under it, written or left out. A panel's look at one entry, which doesn't
    /// walk the rest of the file.
    pub fn properties_under(&self, path: &PropertyPath) -> Result<Vec<Property>, Refused> {
        let parsed = self.ready()?;
        let root = parsed.value.as_partial_reflect();
        Ok(walk::properties_under(root, body(&parsed.tree), &self.text, path)?)
    }

    /// The registry its values go through.
    #[must_use]
    pub fn registry(&self) -> &TypeRegistry {
        &self.registry
    }

    /// How a path calls the entry at `at` of the list at `list`, as of now.
    pub fn entry_path(&self, list: &PropertyPath, at: usize) -> Result<PropertyPath, Refused> {
        let parsed = self.ready()?;
        let value = walk::get(parsed.value.as_partial_reflect(), list)?;
        match value.reflect_ref() {
            ReflectRef::List(items) if at >= items.len() => Err(wrong_type(list, "no such entry")),
            ReflectRef::List(items) => Ok(list.join(walk::step_to_entry(items, at))),
            _ => Err(wrong_type(list, "it isn't a list")),
        }
    }

    fn ready(&self) -> Result<&Parsed<T>, Refused> {
        self.parsed.as_ref().map_err(|failure| Refused::ReadOnly(failure.message().to_owned()))
    }

    /// Sets the property at `path`.
    pub fn set(
        &mut self,
        label: &str,
        path: &PropertyPath,
        value: &dyn PartialReflect,
    ) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let place = walk::positional(parsed.value.as_partial_reflect(), path)?;
        let mut expected = parsed.value.clone();
        let target = walk::get_mut(expected.as_partial_reflect_mut(), &place)?;
        walk::assign(target, value, &self.registry).map_err(|why| wrong_type(path, &why))?;
        self.commit_set(label, path, &place, expected)
    }

    /// [`Self::set`], from RON: what a clipboard, a typed field or a replayed record holds.
    pub fn set_text(&mut self, label: &str, path: &PropertyPath, ron: &str) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let at = walk::get(parsed.value.as_partial_reflect(), path)?;
        let value = self.read_as(at, path, ron)?;
        self.set(label, path, value.as_ref())
    }

    /// Stage related fields of one property before checking the document. Record the property
    /// itself so a rebase can never accept only some of the fields.
    pub(crate) fn set_fields<'a>(
        &mut self,
        label: &str,
        path: &PropertyPath,
        fields: impl Iterator<Item = (&'a PropertyPath, &'a str)>,
    ) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let place = walk::positional(parsed.value.as_partial_reflect(), path)?;
        let mut expected = parsed.value.clone();
        let property = walk::get_mut(expected.as_partial_reflect_mut(), &place)?;
        for (field, literal) in fields {
            let steps = field
                .steps()
                .strip_prefix(path.steps())
                .ok_or_else(|| wrong_type(field, "outside the property being changed"))?;
            let under = steps.iter().fold(PropertyPath::root(), |at, step| at.join(step.clone()));
            let target = walk::get_mut(property, &under)?;
            let value = self.read_as(target, field, literal)?;
            walk::assign(target, value.as_ref(), &self.registry).map_err(|why| wrong_type(field, &why))?;
        }
        self.commit_set(label, path, &place, expected)
    }

    /// [`Self::set`], from RON that goes in the file as it's spelled: what a person typed stays as they
    /// typed it, where [`Self::set_text`] writes the value in the file's style. A spelling that changes
    /// only its spelling is an edit too. Where the file leaves the property out there's no spelling to keep
    /// around it, and this is [`Self::set_text`].
    ///
    /// A number the text spans as one literal, set to a literal that reads alone as one, in a document whose
    /// schema says how ([`Schema::in_place`]), is set in place (M6 T12d): the value where it is, the literal
    /// spliced into the text, the tree's spans after it moved by its length, and the value held to the schema's
    /// rules, with no whole read of the text, which is what that read would make, byte for byte and field for
    /// field. Any other set reads the whole text again and holds it to the value it was to make.
    pub fn set_literal(
        &mut self,
        label: &str,
        path: &PropertyPath,
        literal: &str,
    ) -> Result<Outcome, Refused> {
        self.set_literal_placed(label, path, None, literal)
    }

    /// [`Self::set_literal`], `place` being `path` with each keyed step its entry's place, where the caller found
    /// the entry by its key in the text as it is now (a drag holds the entry it moves by its place, M6 T12): the set
    /// then looks nothing up through a list. A place whose entries don't have those keys is passed over, and the
    /// path's keys looked up. The caller answers for each key being its entry's alone, as a keyed step needs.
    pub fn set_literal_placed(
        &mut self,
        label: &str,
        path: &PropertyPath,
        place: Option<&PropertyPath>,
        literal: &str,
    ) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let old_root = parsed.value.as_partial_reflect();
        let place = match place.filter(|place| walk::placed_as(old_root, path, place)) {
            Some(place) => place.clone(),
            None => spans::timed(Part::Looks, || walk::positional(old_root, path))?,
        };
        let (node, taken) = walk::place(old_root, body(&parsed.tree), &self.text, &place)?;
        if taken < place.steps().len() {
            return self.set_text(label, path, literal);
        }
        if node.text(&self.text) == literal {
            return Ok(Outcome::Unchanged);
        }
        let old = walk::get(old_root, &place)?;
        let value = self.read_as(old, path, literal)?;
        // A literal may change only its spelling. Keep the two spellings through gesture
        // compression and journal recovery. Its guard still compares canonical values.
        let old_text = node.text(&self.text).to_owned();
        let guard = spans::timed(Part::Looks, || self.guard_at(path, &place, None))?;
        let record = |comments_lost| ChangeRecord {
            path: path.clone(),
            op: Op::Set,
            old: Some(old_text),
            new: Some(literal.to_owned()),
            comments_lost,
            rewrote_whole: false,
            guard,
            guard_absorbed: false,
        };
        let span = node.span.clone();
        let rules = self
            .schema
            .in_place
            .filter(|_| parsed.tree.field("type").is_none() || crate::kinds::direct_read::<T>(parsed.version))
            .filter(|_| walk::number_in_place(old_root, &place, node, value.as_ref(), literal));
        if let Some(rules) = rules
            && self.selfsame()
        {
            spans::count_set(true);
            return self.set_in_place(label, (&place, span, literal), value.as_ref(), rules, record(0));
        }
        let parsed = self.ready()?;
        let mut expected = spans::timed(Part::Clone, || parsed.value.clone());
        let target = walk::get_mut(expected.as_partial_reflect_mut(), &place)?;
        walk::assign(target, value.as_ref(), &self.registry).map_err(|why| wrong_type(path, &why))?;
        let splices = [Splice { range: span, text: literal.to_owned() }];
        spans::count_set(false);
        let (parsed, next, comments_lost) = self.check_splices(&splices, &expected, path)?;
        let record = record(comments_lost);
        Ok(spans::timed(Part::Land, || self.land(label, parsed, next, record)))
    }

    /// Whether the value equals itself, asked once a read: a NaN in it never agrees, which a whole read's last check
    /// refuses every set for, so a set in place mustn't land one either (the rule a NaN keeps, M6 T12d).
    fn selfsame(&mut self) -> bool {
        let Ok(parsed) = self.parsed.as_mut() else { return false };
        let value = &parsed.value;
        *parsed.selfsame.get_or_insert_with(|| spans::timed(Part::Compare, || equals_itself(value)))
    }

    /// Sets the number at `place`, spelled in the text over `span`, to `value`, spelled `literal`, in place
    /// ([`Self::set_literal`]): the value held to `rules` first, and left as it was if they refuse it.
    fn set_in_place(
        &mut self,
        label: &str,
        (place, span, literal): (&PropertyPath, std::ops::Range<usize>, &str),
        value: &dyn PartialReflect,
        rules: crate::kinds::Rules<T>,
        record: ChangeRecord,
    ) -> Result<Outcome, Refused> {
        let path = &record.path;
        let registry = Arc::clone(&self.registry);
        let Ok(parsed) = self.parsed.as_mut() else { unreachable!("a set in place is of a text that reads") };
        let target = walk::get_mut(parsed.value.as_partial_reflect_mut(), place)?;
        let was = target.reflect_clone().map_err(|why| wrong_type(path, &why.to_string()))?;
        spans::timed(Part::InPlace, || walk::assign(target, value, &registry))
            .map_err(|why| wrong_type(path, &why))?;
        if let Err(why) = spans::timed(Part::Rules, || rules(&parsed.value)) {
            let target = walk::get_mut(parsed.value.as_partial_reflect_mut(), place)?;
            walk::assign(target, was.as_partial_reflect(), &registry).expect("it held this a moment ago");
            if cfg!(debug_assertions) {
                let next = layout::apply(&self.text, &[Splice { range: span, text: literal.to_owned() }]);
                let whole = next.map(|next| read_whole(&next, self.schema));
                assert!(
                    matches!(&whole, Some(Err(ReadFailure::Parse(words))) if *words == why),
                    "`{path}`: the rules refused a set in place as `{why}`, and a whole read says {:?}",
                    whole.as_ref().map(|whole| whole.as_ref().err())
                );
            }
            return Err(Refused::Document(why));
        }
        let before = cfg!(debug_assertions).then(|| self.text.clone());
        let change = spans::timed(Part::InPlace, || {
            let Ok(parsed) = self.parsed.as_mut() else { unreachable!("it read a moment ago") };
            if span.len() != literal.len() {
                text::respan(&mut parsed.tree, span.clone(), literal.len());
            }
            let Change { at, removed, inserted } = Change::between(&self.text[span.clone()], literal);
            self.previous = None;
            self.text.replace_range(span.clone(), literal);
            Change { at: span.start + at, removed, inserted }
        });
        if let Some(before) = before {
            self.assert_whole_read(path, &before, &change);
        }
        Ok(spans::timed(Part::Land, || self.landed(label, change, record)))
    }

    /// Holds what a set in place left to what a whole read of the text makes, and its change to what the whole
    /// texts' make: a test's check, in a build with debug assertions, that the two never part.
    fn assert_whole_read(&self, path: &PropertyPath, before: &str, change: &Change) {
        let whole = read_whole(&self.text, self.schema).unwrap_or_else(|failure| {
            panic!("`{path}`: a set in place left a text that doesn't read: {failure:?}")
        });
        let Ok(parsed) = &self.parsed else { unreachable!("a set in place leaves a text that reads") };
        assert!(whole.value == parsed.value, "`{path}`: a set in place left another value than a whole read");
        assert_eq!(whole.tree, parsed.tree, "`{path}`: a set in place left other spans than a whole read");
        assert_eq!(*change, Change::between(before, &self.text), "`{path}`: a set in place's change");
    }

    fn read_as(
        &self,
        like: &dyn PartialReflect,
        path: &PropertyPath,
        ron: &str,
    ) -> Result<Box<dyn PartialReflect>, Refused> {
        let info = like
            .get_represented_type_info()
            .ok_or_else(|| wrong_type(path, "it has no type to read that as"))?;
        self.read_type(info, path, ron)
    }

    fn read_type(
        &self,
        info: &TypeInfo,
        path: &PropertyPath,
        ron: &str,
    ) -> Result<Box<dyn PartialReflect>, Refused> {
        let registration = self
            .registry
            .get(info.type_id())
            .ok_or_else(|| wrong_type(path, &format!("`{}` isn't registered", info.type_path())))?;
        write::read(ron, registration, &self.registry).map_err(|error| wrong_type(path, &error.to_string()))
    }

    /// Lands a change to the value at `place`, which is `path` by entries' places, so that it finds the same
    /// thing in the new value when the edit renamed the entry `path` calls.
    fn commit_set(
        &mut self,
        label: &str,
        path: &PropertyPath,
        place: &PropertyPath,
        expected: T,
    ) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let old_root = parsed.value.as_partial_reflect();
        let new_root = expected.as_partial_reflect();
        let (old, new) = (walk::get(old_root, place)?, walk::get(new_root, place)?);
        let (old_text, new_text) =
            (write::canonical(old, &self.registry)?, write::canonical(new, &self.registry)?);
        if old_text == new_text {
            return Ok(Outcome::Unchanged);
        }
        let guard = self.guard_at(path, place, Some(&old_text))?;
        // A field going to `None` leaves the file, which only the struct around it can do.
        let parent = match place.steps().last() {
            Some(Step::Field(_)) if walk::is_none(new) => Some(place.prefix(place.steps().len() - 1)),
            _ => None,
        };
        let plan_at = parent.as_ref().unwrap_or(place);
        let (node, taken) = walk::place(old_root, body(&parsed.tree), &self.text, plan_at)?;
        let mut patch = RonPatch::new(&self.text, &self.registry);
        let to = if taken > 0 && taken == place.steps().len() {
            // A written child is already through any transparent wrapper. Its canonical
            // spellings above established that it changed. A parent still needs a full diff.
            patch.diff_changed(node, old, new)?;
            new
        } else {
            let written = plan_at.prefix(taken);
            let (from, to) = (walk::get(old_root, &written)?, walk::get(new_root, &written)?);
            patch.diff(node, from, to)?;
            to
        };
        let fine = patch.into_splices();
        let rewrite = |document: &Self| -> Result<Vec<Splice>, Refused> {
            let mut patch = RonPatch::new(&document.text, &document.registry);
            patch.replace(node, to)?;
            Ok(patch.into_splices())
        };
        let checked = self.check_splices(&fine, &expected, path);
        let (parsed, next, comments_lost, rewrote_whole) = match checked {
            Ok((parsed, next, lost)) => (parsed, next, lost, false),
            Err(first) => {
                // What's refused for its value stays refused however it's written. Only a plan that came
                // to nothing gets a second try, by the whole value.
                if matches!(first, Refused::Document(_)) && !has_overlap(&fine) {
                    return Err(first);
                }
                let whole = rewrite(self)?;
                let (parsed, next, lost) = self.check_splices(&whole, &expected, path)?;
                (parsed, next, lost, true)
            }
        };
        let record = ChangeRecord {
            path: path.clone(),
            op: Op::Set,
            old: Some(old_text),
            new: Some(new_text),
            comments_lost,
            rewrote_whole,
            guard,
            guard_absorbed: false,
        };
        Ok(self.land(label, parsed, next, record))
    }

    /// Adds `value` to the list at `list`, to be its entry at `at`.
    pub fn insert(
        &mut self,
        label: &str,
        list: &PropertyPath,
        at: usize,
        value: &dyn PartialReflect,
    ) -> Result<Outcome, Refused> {
        self.insert_spelled(label, list, at, value, None)
    }

    /// [`Self::insert`], from RON that goes in the file as it's spelled.
    pub fn insert_literal(
        &mut self,
        label: &str,
        list: &PropertyPath,
        at: usize,
        literal: &str,
    ) -> Result<Outcome, Refused> {
        let (at, value) = self.read_entry(list, at, literal)?;
        self.insert_spelled(label, list, at, value.as_ref(), Some(literal))
    }

    fn insert_spelled(
        &mut self,
        label: &str,
        list: &PropertyPath,
        at: usize,
        value: &dyn PartialReflect,
        literal: Option<&str>,
    ) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let mut expected = parsed.value.clone();
        let target = walk::get_mut(expected.as_partial_reflect_mut(), list)?;
        let ReflectMut::List(items) = target.reflect_mut() else {
            return Err(wrong_type(list, "it isn't a list"));
        };
        if at > items.len() {
            return Err(wrong_type(list, &format!("it has no place {at}")));
        }
        let info = items
            .get_represented_type_info()
            .and_then(|info| info.as_list().ok())
            .ok_or_else(|| wrong_type(list, "its entries have no type"))?;
        if !value.is_dynamic() && !list_holds(info, value) {
            return Err(wrong_type(list, "that isn't what its entries are"));
        }
        // Concrete List::insert panics if a dynamic value cannot be converted to its item type.
        // Perform that fallible conversion before calling it, just as assignment does.
        let entry = converted_entry(items, value, &self.registry)
            .ok_or_else(|| wrong_type(list, "that isn't what its entries are"))?;
        // A list the file leaves out may still hold its default's entries, which a new list of one would lose.
        let was_empty = items.is_empty();
        items.insert(at, entry);
        let new_item = walk::get(expected.as_partial_reflect(), &list.join(Step::Index(at)))?;
        let new_text = write::canonical(new_item, &self.registry)?;
        let guard = match walk::name_of(new_item) {
            Some(_) if self.positional_zone_list(list).is_none() => Guard { owner: list.clone(), was: None },
            _ => self.guard_of(list, Some(list.clone()))?,
        };
        let old_root = parsed.value.as_partial_reflect();
        let (node, taken) = walk::place(old_root, body(&parsed.tree), &self.text, list)?;
        let mut patch = RonPatch::new(&self.text, &self.registry);
        let written = list.prefix(taken);
        let new_root = expected.as_partial_reflect();
        if taken == list.steps().len() {
            match literal {
                Some(literal) => patch.insert_text(node, at, literal)?,
                None => patch.insert_item(node, at, new_item)?,
            }
        } else if let (true, true, Step::Field(name)) =
            (was_empty, taken + 1 == list.steps().len(), &list.steps()[list.steps().len() - 1])
        {
            patch.new_list(node, walk::get(new_root, &written)?, name, new_item, literal)?;
        } else {
            patch.diff(node, walk::get(old_root, &written)?, walk::get(new_root, &written)?)?;
        }
        let splices = patch.into_splices();
        let (parsed, next, comments_lost) = self.check_splices(&splices, &expected, list)?;
        let record = ChangeRecord {
            path: list.clone(),
            op: Op::Insert { at },
            old: None,
            new: Some(new_text),
            comments_lost,
            rewrote_whole: false,
            guard,
            guard_absorbed: false,
        };
        Ok(self.land(label, parsed, next, record))
    }

    /// Adds a new entry to the end of the list at `list`, made from its type alone ([`crate::blank`]): what an
    /// inspector's "add" does. What it starts as is for a person to fill in, and the document's parser may
    /// refuse it, as it would any edit.
    pub fn insert_blank(&mut self, label: &str, list: &PropertyPath) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let value = walk::get(parsed.value.as_partial_reflect(), list)?;
        let ReflectRef::List(items) = value.reflect_ref() else {
            return Err(wrong_type(list, "it isn't a list"));
        };
        let at = items.len();
        let info = value
            .get_represented_type_info()
            .and_then(|info| info.as_list().ok())
            .and_then(|info| self.registry.get_type_info(info.item_ty().id()))
            .ok_or_else(|| wrong_type(list, "its entries have no registered type"))?;
        let entry =
            blank::blank(info, &self.registry).map_err(|error| wrong_type(list, &error.to_string()))?;
        self.insert(label, list, at, entry.as_ref())
    }

    /// Makes the enum at `path` its variant `name`, with that variant's fields new: what picking one in an
    /// inspector does, and turning an `Option` on (`Some`) or off (`None`). The variant it already is stays
    /// as it is.
    pub fn pick_variant(&mut self, label: &str, path: &PropertyPath, name: &str) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let value = walk::get(parsed.value.as_partial_reflect(), path)?;
        if walk::variant(value) == Some(name) {
            return Ok(Outcome::Unchanged);
        }
        let info = value
            .get_represented_type_info()
            .ok_or_else(|| wrong_type(path, "it has no type to pick from"))?;
        let new = blank::blank_variant(info, name, &self.registry)
            .map_err(|error| wrong_type(path, &error.to_string()))?;
        self.set(label, path, new.as_ref())
    }

    /// Takes out the entry at `path`, a list's entry by name or place.
    pub fn remove(&mut self, label: &str, path: &PropertyPath) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let (list, step) = path.split_last().ok_or_else(|| wrong_type(path, "that's the document"))?;
        let list_value = walk::get(parsed.value.as_partial_reflect(), &list)?;
        let ReflectRef::List(items) = list_value.reflect_ref() else {
            return Err(wrong_type(&list, "it isn't a list"));
        };
        let at = place_in_list(items, step).ok_or_else(|| wrong_type(path, "no such entry"))?;
        let old = write::canonical(walk::get(parsed.value.as_partial_reflect(), path)?, &self.registry)?;
        let guard = self
            .guard_of(path, Some(if matches!(step, Step::Key(_)) { path.clone() } else { list.clone() }))?;
        let mut expected = parsed.value.clone();
        let target = walk::get_mut(expected.as_partial_reflect_mut(), &list)?;
        let ReflectMut::List(items) = target.reflect_mut() else {
            return Err(wrong_type(&list, "it isn't a list"));
        };
        drop(items.remove(at));
        let old_root = parsed.value.as_partial_reflect();
        let (node, taken) = walk::place(old_root, body(&parsed.tree), &self.text, &list)?;
        let mut patch = RonPatch::new(&self.text, &self.registry);
        if taken == list.steps().len() {
            patch.remove_item(node, at);
        } else {
            // The file leaves the list out and its default holds entries: what's left of them is written.
            let written = list.prefix(taken);
            patch.diff(
                node,
                walk::get(old_root, &written)?,
                walk::get(expected.as_partial_reflect(), &written)?,
            )?;
        }
        let splices = patch.into_splices();
        let (parsed, next, comments_lost) = self.check_splices(&splices, &expected, path)?;
        let record = ChangeRecord {
            path: path.clone(),
            op: Op::Remove { at },
            old: Some(old),
            new: None,
            comments_lost,
            rewrote_whole: false,
            guard,
            guard_absorbed: false,
        };
        Ok(self.land(label, parsed, next, record))
    }

    /// Moves the entry at `from` of the list at `list` to `to`.
    pub fn reorder(
        &mut self,
        label: &str,
        list: &PropertyPath,
        from: usize,
        to: usize,
    ) -> Result<Outcome, Refused> {
        if from == to {
            return Ok(Outcome::Unchanged);
        }
        let parsed = self.ready()?;
        let guard = self.guard_of(list, Some(list.clone()))?;
        let mut expected = parsed.value.clone();
        let target = walk::get_mut(expected.as_partial_reflect_mut(), list)?;
        let ReflectMut::List(items) = target.reflect_mut() else {
            return Err(wrong_type(list, "it isn't a list"));
        };
        if from >= items.len() || to >= items.len() {
            return Err(wrong_type(list, &format!("it has {} entries", items.len())));
        }
        let moved = items.remove(from);
        items.insert(to, moved);
        let old_root = parsed.value.as_partial_reflect();
        let (node, taken) = walk::place(old_root, body(&parsed.tree), &self.text, list)?;
        let mut patch = RonPatch::new(&self.text, &self.registry);
        if taken == list.steps().len() {
            patch.reorder_item(node, from, to);
        } else {
            let written = list.prefix(taken);
            patch.diff(
                node,
                walk::get(old_root, &written)?,
                walk::get(expected.as_partial_reflect(), &written)?,
            )?;
        }
        let splices = patch.into_splices();
        let (parsed, next, comments_lost) = self.check_splices(&splices, &expected, list)?;
        let record = ChangeRecord {
            path: list.clone(),
            op: Op::Reorder { from, to },
            old: None,
            new: None,
            comments_lost,
            rewrote_whole: false,
            guard,
            guard_absorbed: false,
        };
        Ok(self.land(label, parsed, next, record))
    }

    /// Generated keys in a v1 zone are positions. Guard the list even when the supplied
    /// path uses the same spelling as a stable v2 key.
    fn positional_zone_list(&self, path: &PropertyPath) -> Option<PropertyPath> {
        if self.written_version() == Some(1)
            && std::any::TypeId::of::<T>() == std::any::TypeId::of::<sapphire_zone::ZoneDocument>()
            && let Some(Step::Field(field)) = path.steps().first()
            && sapphire_zone::IdList::of_field(field).is_some()
        {
            return Some(path.prefix(1));
        }
        None
    }

    /// [`Self::guard_of`] of a set at `path`, its owner looked at by its place in `place`, which is `path` with its
    /// entries by their places: no keyed step looked up again.
    fn guard_at(
        &self,
        path: &PropertyPath,
        place: &PropertyPath,
        canonical: Option<&str>,
    ) -> Result<Guard, Refused> {
        let parsed = self.ready()?;
        let owner = self.positional_zone_list(path).unwrap_or_else(|| path.owner());
        if owner == *path
            && let Some(old) = canonical
        {
            return Ok(Guard { owner, was: Some(old.to_owned()) });
        }
        let at = walk::get(parsed.value.as_partial_reflect(), &place.prefix(owner.steps().len()))?;
        Ok(Guard { owner, was: Some(write::canonical(at, &self.registry)?) })
    }

    fn guard_of(&self, path: &PropertyPath, owner: Option<PropertyPath>) -> Result<Guard, Refused> {
        let parsed = self.ready()?;
        let owner = self.positional_zone_list(path).or(owner).unwrap_or_else(|| path.clone());
        let was = write::canonical(walk::get(parsed.value.as_partial_reflect(), &owner)?, &self.registry)?;
        Ok(Guard { owner, was: Some(was) })
    }

    /// The new text, held to the document's parser and the value it was to make.
    fn check_splices(
        &self,
        splices: &[Splice],
        expected: &T,
        path: &PropertyPath,
    ) -> Result<(Parsed<T>, String, usize), Refused> {
        let next = spans::timed(Part::Splice, || layout::apply(&self.text, splices))
            .ok_or_else(|| Refused::Disagrees { path: path.to_string() })?;
        let parsed = read(&next, self.schema).map_err(|failure| match failure {
            ReadFailure::Parse(message) => Refused::Document(message),
            ReadFailure::Scan(_) => Refused::Disagrees { path: path.to_string() },
        })?;
        if spans::timed(Part::Compare, || parsed.value != *expected) {
            return Err(Refused::Disagrees { path: path.to_string() });
        }
        // A reorder may move a comment from one splice to another. Count exact matches
        // across the edit, accounting for repeated comments individually.
        let mut kept = std::collections::BTreeMap::<_, usize>::new();
        for comment in splices.iter().flat_map(|splice| text::comments(&splice.text)) {
            *kept.entry(comment).or_default() += 1;
        }
        let mut lost = 0;
        for splice in splices {
            for comment in text::comments(&self.text[splice.range.clone()]) {
                match kept.get_mut(comment) {
                    Some(count) if *count > 0 => *count -= 1,
                    _ => lost += 1,
                }
            }
        }
        Ok((parsed, next, lost))
    }

    /// Lands an edit's checked text. One that left every byte as it was is no edit, whatever it said it did (a
    /// value the file spells as it already was, `-0.0` in a field it leaves out at 0; a reorder of two entries
    /// spelled alike): nothing to undo, no redo cleared, no new revision.
    fn land(&mut self, label: &str, parsed: Parsed<T>, next: String, record: ChangeRecord) -> Outcome {
        if next == self.text {
            return Outcome::Unchanged;
        }
        let change = Change::between(&self.text, &next);
        self.exchange_checked(next, parsed);
        self.landed(label, change, record)
    }

    /// Keep the previous read for an immediate undo or redo. Never retain a second tree for a large
    /// source (districts span megabytes), a gesture's intermediate texts, or a value touched in place.
    /// A set in place always fills `selfsame` before changing anything.
    fn exchange_checked(&mut self, text: String, parsed: Parsed<T>) {
        const MAX_SOURCE: usize = 64 * 1024;
        let before = std::mem::replace(&mut self.text, text);
        let old = std::mem::replace(&mut self.parsed, Ok(parsed));
        self.previous = match old {
            Ok(old)
                if self.deterministic
                    && old.selfsame.is_none()
                    && self.gesture.is_none()
                    && self.history_limit >= HISTORY_LIMIT
                    && before.capacity() <= MAX_SOURCE =>
            {
                Some(Box::new((before, old)))
            }
            _ => None,
        };
        self.last_good = None;
    }

    /// An edit's change of the text and its record, landed: a new revision, and the record absorbed into the gesture
    /// under way and its change logged, or a step of its own.
    fn landed(&mut self, label: &str, change: Change, record: ChangeRecord) -> Outcome {
        self.changed();
        match &mut self.gesture {
            Some(gesture) => {
                let absorbed = absorb(&mut gesture.records, record);
                gesture.logged.push((self.revision, change, Some(absorbed)));
            }
            None => self.push_step(HistoryStep { label: label.to_owned(), change, records: vec![record] }),
        }
        Outcome::Changed
    }

    /// Runs `edit` as one edit: every set it makes lands, or none does and the text is as it was. It's a step
    /// of its own, under `label`, or part of the gesture in progress if there's one. The closure may
    /// make property edits and nested `together` calls; it must not manipulate history, gestures or
    /// the saved/disk state itself.
    pub fn together<R, E>(
        &mut self,
        label: &str,
        edit: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        if self.gesture.is_none() {
            self.begin_gesture(label);
            let result = edit(self);
            match result {
                Ok(_) => self.end_gesture(),
                Err(_) => self.cancel_gesture(),
            }
            return result;
        }
        self.hold_log();
        let mark = self.mark();
        let result = edit(self);
        if result.is_err() {
            self.roll_back(mark);
        }
        self.release_log();
        result
    }

    /// Keeps the gesture's log until [`Self::release_log`], for a [`Mark`] taken now to take back along: what
    /// [`Self::together`], and a set's, do around their edit. A mark is good until the last hold under way is let
    /// go, so a mark taken with none under way is good until the next `together` returns.
    pub(crate) fn hold_log(&mut self) {
        if let Some(gesture) = &mut self.gesture {
            gesture.held += 1;
        }
    }

    /// Lets go of a [`Self::hold_log`]: with the last of them, of the gesture's log, whose marks then take nothing
    /// back (M6 T12d). A gesture's log so holds only what its outermost edit under way did.
    pub(crate) fn release_log(&mut self) {
        if let Some(gesture) = &mut self.gesture {
            gesture.held = gesture.held.saturating_sub(1);
            if gesture.held == 0 {
                gesture.logged = Vec::new();
                gesture.serial = NEXT_GESTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// How many changes the gesture under way holds for its marks to take back along: none, or none once the
    /// outermost [`Self::together`] under way returns.
    #[must_use]
    pub fn logged(&self) -> usize {
        self.gesture.as_ref().map_or(0, |gesture| gesture.logged.len())
    }

    /// Starts a gesture: edits until [`Self::end_gesture`] are one step of undo. One in progress ends, as
    /// a step of its own.
    pub fn begin_gesture(&mut self, label: &str) {
        self.end_gesture();
        self.gesture = Some(Gesture {
            label: label.to_owned(),
            start: self.text.clone(),
            records: Vec::new(),
            serial: NEXT_GESTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            logged: Vec::new(),
            held: 0,
        });
    }

    /// Ends a gesture as one step. One that left the bytes as they were is no step, and redo stays.
    pub fn end_gesture(&mut self) {
        if let Some(gesture) = self.gesture.take()
            && gesture.start != self.text
        {
            let change = Change::between(&gesture.start, &self.text);
            self.push_step(HistoryStep { label: gesture.label, change, records: gesture.records });
        }
    }

    /// A new step of history. If the file's text was undone from, it's a branch history can't get back to the
    /// file along, so a rebase can't say what's unsaved.
    fn push_step(&mut self, step: HistoryStep) {
        if self.saved_at.is_some_and(|saved| saved > self.undo.len()) {
            self.saved_at = None;
        }
        let held = Held::new(step);
        self.undo.push(held);
        self.redo.clear();
        self.forget_past_limit();
    }

    /// The ID of the step undo would take back, a gesture under way having ended. `None` with nothing to undo,
    /// or with a gesture under way that has changed the text, which is a step with no ID yet.
    #[must_use]
    pub fn undo_id(&self) -> Option<StepId> {
        match &self.gesture {
            Some(gesture) if gesture.start != self.text => None,
            _ => self.undo.last().map(|held| held.id),
        }
    }

    /// The ID of the step redo would bring back.
    #[must_use]
    pub fn redo_id(&self) -> Option<StepId> {
        self.redo.last().map(|held| held.id)
    }

    /// Lets go of the redo if a step in it is older than `step`: a step of another document made since it was
    /// undone, which a new step of this one's own would have cleared it for. Documents edited as one, like a
    /// zone and its layers (M6 T8b), keep one history order this way.
    pub fn forget_redo_before(&mut self, step: StepId) {
        if self.redo.iter().any(|held| held.id < step) {
            if self.saved_at.is_some_and(|saved| saved > self.undo.len()) {
                self.saved_at = None;
            }
            self.redo.clear();
        }
    }

    /// Whether the step is in this document's undo (with `redo`, in its redo): not once undo or redo moved it to
    /// the other, the cap let it go, a new edit cleared the redo it was in, or a rebase laid it back as a step of
    /// its own.
    #[must_use]
    pub fn holds(&self, id: StepId, redo: bool) -> bool {
        let steps = if redo { &self.redo } else { &self.undo };
        steps.iter().any(|held| held.id == id)
    }

    /// Whether reaching the saved text crosses this step, by undo or redo. Unknown when history has
    /// lost the step or the save point.
    pub(crate) fn crosses_save(&self, id: StepId) -> Option<bool> {
        let saved = self.saved_at?;
        if let Some(at) = self.undo.iter().position(|held| held.id == id) {
            return Some(at >= saved);
        }
        let at = self.redo.iter().rev().position(|held| held.id == id)?;
        Some(self.undo.len() + at < saved)
    }

    /// Where the text stands in the gesture under way, now: no copy of the text or the records (M6 T12d).
    #[must_use]
    pub fn mark(&self) -> Mark {
        Mark(Marked::Text(self.gesture.as_ref().map(|gesture| {
            let len = gesture.logged.len();
            (gesture.prefix_id(len), len)
        })))
    }

    /// Takes the text and the gesture's records back to `mark`, inside the gesture it was made in, as
    /// [`Self::together`] does when its edit fails: the changes the gesture logged since, undone newest first, so
    /// both are the mark's byte for byte. A gesture that has ended since keeps what it did, as does one whose log was
    /// released or whose marked prefix was discarded by an earlier rollback.
    pub fn roll_back(&mut self, mark: Mark) {
        let Marked::Text(Some((prefix, logged))) = mark.0 else { return };
        let Some(gesture) = &mut self.gesture else { return };
        if gesture.logged.len() <= logged || gesture.prefix_id(logged) != prefix {
            return;
        }
        let mut text = std::mem::take(&mut self.text);
        for (_, change, absorbed) in gesture.logged.drain(logged..).rev() {
            text = change.undo(&text).expect("a gesture's changes are undone in the order they were made");
            if let Some(absorbed) = absorbed {
                absorbed.take_back(&mut gesture.records);
            }
        }
        self.replace_text(text);
    }

    /// Lets go of the oldest steps until what's held fits, or only the newest is left. A save point that goes
    /// with them can't be got back to, which is what `saved_at` being `None` says.
    fn forget_past_limit(&mut self) {
        let mut held: usize = self.undo.iter().chain(&self.redo).map(|held| held.step.bytes()).sum();
        let mut gone = 0;
        // Keep the nearest undo step when possible. Redo runs from the vector's end, so dropping
        // its prefix later forgets the farthest future without breaking the remaining splice chain.
        while held > self.history_limit && gone + 1 < self.undo.len() {
            held -= self.undo[gone].step.bytes();
            gone += 1;
        }
        if gone > 0 {
            self.undo.drain(..gone);
            self.forgotten += gone;
            self.saved_at = self.saved_at.and_then(|saved| saved.checked_sub(gone));
        }
        let mut gone_redo = 0;
        while held > self.history_limit && self.undo.len() + self.redo.len() - gone_redo > 1 {
            held -= self.redo[gone_redo].step.bytes();
            gone_redo += 1;
        }
        if gone_redo > 0 {
            self.redo.drain(..gone_redo);
            // A saved point in the discarded future can no longer identify replayable unsaved edits.
            if self.saved_at.is_some_and(|saved| saved > self.undo.len() + self.redo.len()) {
                self.saved_at = None;
            }
        }
    }

    /// Ends a gesture by taking back what it did, leaving no step of undo.
    pub fn cancel_gesture(&mut self) {
        if let Some(gesture) = self.gesture.take()
            && gesture.start != self.text
        {
            self.set_raw_text(gesture.start);
        }
    }

    /// What history holds past the last save, oldest first, with a gesture under way as the last step, so
    /// undoing them all from the text gives [`Self::disk`]. `None` where history can't say: after an undo past
    /// the save and a new edit, after [`Self::keep_mine`], or once the cap took the save point.
    #[must_use]
    pub fn unsaved(&self) -> Option<Vec<HistoryStep>> {
        let saved = self.saved_at.filter(|saved| *saved <= self.undo.len())?;
        let mut steps: Vec<HistoryStep> = self.undo[saved..].iter().map(|held| held.step.clone()).collect();
        steps.extend(self.gesture_step());
        Some(steps)
    }

    pub(crate) fn unsaved_ids(&self) -> Vec<StepId> {
        let Some(saved) = self.saved_at.filter(|saved| *saved <= self.undo.len()) else { return Vec::new() };
        self.undo[saved..].iter().map(|held| held.id).collect()
    }

    /// Where [`Self::unsaved`] stands short of a gesture under way: `None` where it can't say.
    #[must_use]
    pub fn unsaved_mark(&self) -> Option<UnsavedMark> {
        let saved = self.saved_at.filter(|saved| *saved <= self.undo.len())?;
        Some(UnsavedMark {
            opened: self.opened,
            saved,
            steps: self.undo.len(),
            newest: self.undo.last().map(|held| held.id),
        })
    }

    /// The gesture under way as the step it would end as: `None` with none, or with one that hasn't changed the
    /// text.
    #[must_use]
    pub fn gesture_step(&self) -> Option<HistoryStep> {
        let gesture = self.gesture.as_ref().filter(|gesture| gesture.start != self.text)?;
        Some(HistoryStep {
            label: gesture.label.clone(),
            change: Change::between(&gesture.start, &self.text),
            records: gesture.records.clone(),
        })
    }

    /// The last step of undo.
    #[must_use]
    pub fn last_step(&self) -> Option<&HistoryStep> {
        self.undo.last().map(|held| &held.step)
    }

    /// What undo would take back.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        match &self.gesture {
            Some(gesture) if gesture.start != self.text => Some(&gesture.label),
            _ => self.undo.last().map(|held| held.step.label.as_str()),
        }
    }

    /// What redo would bring back.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|held| held.step.label.as_str())
    }

    /// Takes back the last step. A gesture in progress ends first.
    pub fn undo(&mut self) -> bool {
        self.end_gesture();
        let Some(held) = self.undo.pop() else { return false };
        self.restore_history(held.step.change.undo(&self.text).expect("undo runs in the order it was done"));
        self.redo.push(held);
        true
    }

    /// Does the last undone step again.
    pub fn redo(&mut self) -> bool {
        self.end_gesture();
        let Some(held) = self.redo.pop() else { return false };
        self.restore_history(held.step.change.redo(&self.text).expect("redo runs in the order it was done"));
        self.undo.push(held);
        true
    }

    /// Undo and redo still apply the step to the actual text. Reuse its destination's whole read
    /// only for identical bytes. A miss, including any failure, takes the ordinary parse path.
    fn restore_history(&mut self, text: String) {
        if let Some(previous) = self.previous.take()
            && previous.0 == text
        {
            self.exchange_checked(text, previous.1);
            self.changed();
        } else {
            self.replace_text(text);
        }
    }

    /// Replaces the text, read again: a change a gesture under way logs ([`Gesture::logged`]).
    fn set_raw_text(&mut self, text: String) {
        let change = self.gesture.as_ref().map(|_| Change::between(&self.text, &text));
        self.replace_text(text);
        if let (Some(gesture), Some(change)) = (&mut self.gesture, change) {
            gesture.logged.push((self.revision, change, None));
        }
    }

    /// [`Self::set_raw_text`], logging nothing: what a roll back along the log does.
    fn replace_text(&mut self, text: String) {
        let next = read(&text, self.schema);
        self.install_text(text, next);
    }

    fn install_text(&mut self, text: String, next: Result<Parsed<T>, ReadFailure>) {
        self.previous = None;
        let prior = std::mem::replace(&mut self.parsed, next);
        if self.parsed.is_ok() {
            self.last_good = None;
        } else if let Ok(parsed) = prior {
            self.last_good = Some(parsed.value);
        }
        self.text = text;
        self.changed();
    }

    /// The file changed on disk to `disk`, and its text replaces what's here, as one step undo can take
    /// back. What was unsaved stays in the history beneath it. T3's two buttons are this and
    /// [`Self::keep_mine`], and [`Self::rebase_on_disk`] is the third.
    pub fn take_disk(&mut self, label: &str, disk: String) {
        self.end_gesture();
        if disk != self.text {
            self.push_step(external_step(label, &self.text, &disk));
            self.set_raw_text(disk.clone());
        }
        self.disk = disk.into_bytes();
        self.dirty = OnceLock::from(false);
        self.saved_at = Some(self.undo.len());
    }

    /// Replaces the whole text with `text`, as one step undo can take back: an edit a value can't say, such as a
    /// migration that writes what a document already reads as, at a newer version (a zone's IDs, M6 T8a).
    /// Refused, with the text as it was, unless `text` reads as this document's very value.
    pub fn rewrite(&mut self, label: &str, text: String) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        if text == self.text {
            return Ok(Outcome::Unchanged);
        }
        let read =
            read(&text, self.schema).map_err(|failure| Refused::Document(failure.message().to_owned()))?;
        if read.value != parsed.value {
            return Err(Refused::Document(
                "the text it was given doesn't read as what this one does".to_owned(),
            ));
        }
        self.end_gesture();
        self.push_step(external_step(label, &self.text, &text));
        self.install_text(text, Ok(read));
        Ok(Outcome::Changed)
    }

    /// The file changed on disk to `disk`. Takes it, as a step undo can take back, and puts unsaved records
    /// back on top by path. A record lands if its [`Guard`] still holds: what it was changing says what it
    /// said, whatever a comment or a spelling around it did, and an entry it reached by a place is the same
    /// entry. It's refused if not, and a text that doesn't read refuses them all.
    ///
    /// What's unsaved is what the history holds past the last save. After an undo past that save and a new
    /// edit, or after [`Self::keep_mine`], history can't say, so nothing's laid back on top, and it's all still
    /// in undo beneath the file's text: [`Rebased::beneath`] says so.
    ///
    /// An editor can show this before committing to it by trying it on a clone of the document's records:
    /// saying no is [`Self::keep_mine`].
    pub fn rebase_on_disk(&mut self, disk: String) -> Rebased {
        self.end_gesture();
        if disk.as_bytes() == self.disk {
            return Rebased::default();
        }
        let was_dirty = self.is_dirty();
        let unsaved: Vec<HistoryStep> = match self.saved_at {
            Some(saved) if saved <= self.undo.len() => {
                self.undo.split_off(saved).into_iter().map(|held| held.step).collect()
            }
            _ => Vec::new(),
        };
        if !unsaved.is_empty() {
            // Intermediate undo texts are never observed. Read the base once so it
            // remains the last good value if the incoming file fails to parse.
            let mut base = std::mem::take(&mut self.text);
            for step in unsaved.iter().rev() {
                base = step.change.undo(&base).expect("undo runs in the order it was done");
            }
            self.replace_text(base);
        }
        self.push_step(external_step("the file changed on disk", &self.text, &disk));
        self.set_raw_text(disk.clone());
        self.disk = disk.into_bytes();
        self.dirty = OnceLock::from(false);
        self.saved_at = Some(self.undo.len());
        let beneath = was_dirty && unsaved.is_empty();
        self.replay_steps(unsaved, beneath)
    }

    /// Try the records on a fresh copy of the incoming text, leaving undo and the original text intact.
    pub(crate) fn preview_rebase(&self, disk: &str) -> Rebased {
        let steps = self.unsaved().unwrap_or_default();
        if steps.is_empty() || steps.iter().any(|step| step.records.is_empty()) {
            return Rebased { beneath: self.is_dirty(), ..Rebased::default() };
        }
        Self::open(disk.to_owned(), self.schema, Arc::clone(&self.registry)).replay_steps(steps, false)
    }

    fn replay_steps(&mut self, unsaved: Vec<HistoryStep>, beneath: bool) -> Rebased {
        let mut rebased = Rebased { beneath, ..Rebased::default() };
        for step in unsaved {
            let HistoryStep { label, records, .. } = step;
            // A step goes back as one step.
            let before = self.undo_id();
            self.begin_gesture(&label);
            let mut checked = std::collections::HashSet::new();
            for record in records {
                // Older journals could absorb a positional guard into an unguarded insertion.
                // Require a successful check, even when no replay has failed yet.
                let owner = &record.guard.owner;
                let result = if record.guard_absorbed && !checked.contains(owner) {
                    Err(Refused::Document(format!("no successful earlier check of `{owner}`")))
                } else {
                    self.replay(&label, &record)
                };
                if result.is_err() {
                    checked.remove(owner);
                } else if record.guard.was.is_some() {
                    checked.insert(owner.clone());
                }
                match result {
                    Ok(_) => rebased.kept += 1,
                    Err(why) => rebased.refused.push(RefusedRecord {
                        label: label.clone(),
                        record,
                        why: why.to_string(),
                    }),
                }
            }
            self.end_gesture();
            rebased.steps.push(self.undo_id().filter(|id| Some(*id) != before));
        }
        rebased
    }

    /// Settles a change on disk by keeping the text here: the next save overwrites the file with it. `disk`
    /// is the bytes there, which needn't be text.
    pub fn keep_mine(&mut self, disk: impl Into<Vec<u8>>) {
        self.end_gesture();
        self.disk = disk.into();
        self.saved_at = None;
        // The text's the same, but what it's unsaved against isn't: the journal's entry is written again.
        self.changed();
    }

    /// Does `record` again on the text as it is now, by its path and its values.
    fn replay(&mut self, label: &str, record: &ChangeRecord) -> Result<Outcome, Refused> {
        let parsed = self.ready()?;
        let root = parsed.value.as_partial_reflect();
        let path = &record.path;
        let stale = |why: String| Refused::Document(why);
        // An older journal, or a v2 edit over a downgrade, can carry only a keyed field guard.
        if let Some(list) = self.positional_zone_list(path)
            && (record.guard.owner != list || (record.guard.was.is_none() && !record.guard_absorbed))
        {
            return Err(stale(format!("`{list}` has positional IDs in a version 1 zone")));
        }
        match (&record.guard.was, walk::get(root, &record.guard.owner)) {
            (Some(was), Ok(now)) => {
                if write::canonical(now, &self.registry)? != *was {
                    return Err(stale(format!("`{}` changed in the file", record.guard.owner)));
                }
            }
            (Some(_), Err(_)) => return Err(stale(format!("the file has no `{}` now", record.guard.owner))),
            (None, _) => {}
        }
        match record.op {
            Op::Set => {
                let new = record.new.as_deref().ok_or_else(|| stale("a set with no value".to_owned()))?;
                // A value edit always records canonical RON. Another spelling, including a
                // comment, came from set_literal and would be lost through a value edit.
                let value = self.read_as(walk::get(root, path)?, path, new)?;
                if write::canonical(value.as_ref(), &self.registry)? == new
                    && self.set(label, path, value.as_ref())? == Outcome::Changed
                {
                    return Ok(Outcome::Changed);
                }
                // The guard held, so the file at most respelled the value a new one replaces, or left it
                // out. A change of spelling alone replays only where the source spelling still agrees,
                // and no comment of the file's is written over. Older records kept no distinction
                // between two spellings of one value.
                let parsed = self.ready()?;
                let root = parsed.value.as_partial_reflect();
                let (node, taken) = walk::place(root, body(&parsed.tree), &self.text, path)?;
                let now = node.text(&self.text);
                let was = write::canonical(walk::get(root, path)?, &self.registry)?;
                let new_value = write::canonical(value.as_ref(), &self.registry)? != was;
                if taken < path.steps().len() {
                    if new_value {
                        return self.set_literal(label, path, new);
                    }
                } else if record.old.as_deref() != Some(new) {
                    if now == new {
                        return Ok(Outcome::Unchanged);
                    }
                    if Some(now) == record.old.as_deref() || (new_value && text::comments(now).is_empty()) {
                        return self.set_literal(label, path, new);
                    }
                }
                Err(stale(format!("the spelling of `{path}` could not be carried")))
            }
            Op::Insert { at } => {
                let new =
                    record.new.as_deref().ok_or_else(|| stale("a new entry with no value".to_owned()))?;
                let (at, value) = self.read_entry(path, at, new)?;
                if let Some(name) = walk::name_of(value.as_ref())
                    && self.names_in(path)?.iter().any(|existing| existing == name)
                {
                    return Err(stale(format!("the file has its own `{name}` in `{path}` now")));
                }
                self.insert(label, path, at, value.as_ref())
            }
            Op::Remove { .. } => self.remove(label, path),
            Op::Reorder { from, to } => self.reorder(label, path, from, to),
        }
    }

    fn read_entry(
        &self,
        list: &PropertyPath,
        at: usize,
        ron: &str,
    ) -> Result<(usize, Box<dyn PartialReflect>), Refused> {
        let parsed = self.ready()?;
        let value = walk::get(parsed.value.as_partial_reflect(), list)?;
        let ReflectRef::List(items) = value.reflect_ref() else {
            return Err(wrong_type(list, "it isn't a list"));
        };
        let info = value
            .get_represented_type_info()
            .and_then(|info| info.as_list().ok())
            .and_then(|info| self.registry.get_type_info(info.item_ty().id()))
            .ok_or_else(|| wrong_type(list, "its entries have no registered type"))?;
        let entry = self.read_type(info, list, ron)?;
        Ok((at.min(items.len()), entry))
    }

    fn names_in(&self, list: &PropertyPath) -> Result<Vec<String>, Refused> {
        let parsed = self.ready()?;
        let ReflectRef::List(items) = walk::get(parsed.value.as_partial_reflect(), list)?.reflect_ref()
        else {
            return Err(wrong_type(list, "it isn't a list"));
        };
        Ok(items.iter().filter_map(walk::name_of).map(ToOwned::to_owned).collect())
    }
}

/// A step that came from outside: all it knows is the bytes.
fn external_step(label: &str, before: &str, after: &str) -> HistoryStep {
    let record = ChangeRecord {
        path: PropertyPath::root(),
        op: Op::Set,
        old: None,
        new: None,
        comments_lost: 0,
        rewrote_whole: true,
        guard: Guard { owner: PropertyPath::root(), was: None },
        guard_absorbed: false,
    };
    HistoryStep { label: label.to_owned(), change: Change::between(before, after), records: vec![record] }
}

fn place_in_list(items: &dyn bevy_reflect::list::List, step: &Step) -> Option<usize> {
    match step {
        Step::Index(at) => (*at < items.len()).then_some(*at),
        Step::Key(key) => {
            let found = items.iter().position(|entry| walk::name_of(entry) == Some(key));
            walk::count_key_steps(found.map_or(items.len(), |at| at + 1));
            found
        }
        _ => None,
    }
}

/// Resolves the list's fallible item conversion before invoking its infallible insert API.
fn converted_entry(
    list: &dyn bevy_reflect::list::List,
    value: &dyn PartialReflect,
    registry: &TypeRegistry,
) -> Option<Box<dyn PartialReflect>> {
    let info = list.get_represented_type_info()?;
    if let Some(from) = registry.get_type_data::<ReflectFromReflect>(info.as_list().ok()?.item_ty().id()) {
        return from.from_reflect(value).map(|entry| entry.into_partial_reflect());
    }
    // Tuple and array registrations don't expose ReflectFromReflect. A singleton of the owning
    // list still performs that exact conversion through its statically known item type.
    let mut singleton = bevy_reflect::list::DynamicList::default();
    singleton.push_box(value.to_dynamic().ok()?);
    let mut converted =
        registry.get_type_data::<ReflectFromReflect>(info.type_id())?.from_reflect(&singleton)?;
    let ReflectMut::List(converted) = converted.reflect_mut() else { return None };
    (converted.len() == 1).then(|| converted.remove(0))
}

fn list_holds(list: &bevy_reflect::list::ListInfo, value: &dyn PartialReflect) -> bool {
    value.get_represented_type_info().is_some_and(|info| info.type_id() == list.item_ty().id())
}

fn wrong_type(path: &PropertyPath, why: &str) -> Refused {
    Refused::WrongType { path: path.to_string(), why: why.to_owned() }
}

fn has_overlap(splices: &[Splice]) -> bool {
    let mut ranges: Vec<_> = splices.iter().map(|splice| splice.range.clone()).collect();
    ranges.sort_by_key(|range| range.start);
    ranges.windows(2).any(|pair| pair[1].start < pair[0].end)
}

/// A document's body: under its envelope's `data`, or all of it if it hasn't one.
pub(crate) fn body(tree: &Node) -> &Node {
    tree.field("data").filter(|_| tree.field("type").is_some()).unwrap_or(tree)
}

/// Reads a text: the document it says, and the tree of where it says it, held to each other.
fn read<T: Reflect>(text: &str, schema: Schema<T>) -> Result<Parsed<T>, ReadFailure> {
    let value = spans::timed(Part::Parse, || (schema.parse)(text)).map_err(ReadFailure::Parse)?;
    let tree = spans::timed(Part::Scan, || scanned(text))?;
    spans::timed(Part::Agree, || walk::agreement(value.as_partial_reflect(), body(&tree), text))
        .map_err(ReadFailure::Scan)?;
    Ok(Parsed { value, version: tree.version(text), tree, selfsame: None })
}

/// [`read`], untimed: a debug build's check of a set in place, which isn't a part of the set.
fn read_whole<T: Reflect>(text: &str, schema: Schema<T>) -> Result<Parsed<T>, ReadFailure> {
    let value = (schema.parse)(text).map_err(ReadFailure::Parse)?;
    let tree = scanned(text)?;
    walk::agreement(value.as_partial_reflect(), body(&tree), text).map_err(ReadFailure::Scan)?;
    Ok(Parsed { value, version: tree.version(text), tree, selfsame: None })
}

/// `value == value`: false for one that holds a NaN.
fn equals_itself<T: PartialEq>(value: &T) -> bool {
    let other = value;
    value == other
}

fn scanned(text: &str) -> Result<Node, ReadFailure> {
    text::scan(text)
        .map_err(|error| ReadFailure::Scan(format!("the scan stopped at byte {}: {}", error.at, error.what)))
}
