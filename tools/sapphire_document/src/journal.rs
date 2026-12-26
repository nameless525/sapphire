//! The journal (M6 T3): what an editor hasn't saved, kept on disk after each step, so an editor that stops
//! without saving, by a crash or a kill, loses none of it.
//!
//! Each editor keeps a session of its own under the journal's folder (`target/editor_journal/` in a
//! repository), a folder holding a [`JournalEntry`] for each document with unsaved bytes, written whole through a
//! [`Temporary`] and a rename, so a kill mid-write leaves the entry before it. A session holds a lock on its
//! folder for as long as it runs, which the operating system lets go of however the editor stops, so an editor
//! starting knows which sessions ended without closing: their entries are its [`Offer`]s, and it holds their
//! locks too while it offers them, so two editors starting together don't offer the same text twice. A session
//! that closes, because its editor quit with nothing unsaved or a person chose to lose it, takes its folder with
//! it.
//!
//! An entry is the text, the hash of the bytes its edits were made over, and those edits as the steps history
//! holds, which is what the document model's rebase lays back on a file that moved on
//! ([`crate::DocumentSet::recover`]). Nothing here writes a source: an offer taken becomes a document with
//! unsaved bytes, or one in conflict with its file, and only a save writes it.
//!
//! A binary document's entry (M6 T13a, version 3) holds no text and no steps: its bytes are whole in a file beside
//! it, named by their hash, which the entry holds, with the hash of the bytes its edits were made over
//! ([`Unsaved::Bytes`], [`crate::DocumentSet::recover_binary`]). The bytes are written first, through a temporary
//! of their own, and the entry after them, so a kill between the two leaves the last entry and the bytes it names;
//! the bytes it named before go once the new entry is in place.
//!
//! A gesture's frames (M6 T12f, version 4) aren't each the entry whole: on a district's zone that was megabytes a
//! frame for as long as a person drags. An entry written whole while a gesture is under way says version 4, and
//! each frame after it appends to its file a change ([`JournalChange`]): the gesture as the step it would end as,
//! in place of the entry's steps from the gesture on. The gesture's step holds the splice from where it began, so a
//! change is the size of what the gesture changed, not of the file, and the last one whole is all a reader needs.
//! Each is framed by its length and hash, so a kill mid-append leaves a torn last change that reads as none, and
//! the one before it stands. The entry is written whole again when the gesture ends, after
//! [`CHANGES_BEFORE_WHOLE`] changes, when the changes would come to more bytes than the entry whole, and when
//! anything but the gesture moved; what's unsaved with no gesture under way is written whole at version 2, as
//! before (but for an entry a gesture's last frame wrote whole, which stays at 4 until the next change). Reading an
//! entry ([`JournalEntry::read`]) lays its last change on it, so an offer is the entry as the last frame left it; a
//! change that has its hash but doesn't lay, which only a writer's fault leaves, is passed over for the one before
//! it, and named.
//!
//! Entries linking moves across layers use version 5, or 6 after a partial save. Their text and gesture frames
//! follow the same rules, but an older reader must not take just one side of the move.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, TryLockError};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sapphire_assets::AssetId;
use serde::{Deserialize, Serialize, Serializer};

use crate::disk::Temporary;
use crate::document::UnsavedMark;
use crate::record::HistoryStep;
use crate::set::DocumentSet;

/// A text written whole while a gesture is under way, which changes may follow
/// in its file ([`JournalChange`], M6 T12f).
pub const JOURNAL_VERSION: u32 = 4;
/// A text in an unsaved layer move, with or without a gesture.
pub const LAYER_MOVE_VERSION: u32 = 5;
/// A linked move where at least one participant has reached disk already.
pub const PARTIAL_MOVE_VERSION: u32 = 6;
/// What a binary document's entry ([`Unsaved::Bytes`]) says.
pub const BINARY_JOURNAL_VERSION: u32 = 3;
/// What a text's entry says with no gesture under way: 2 holds its text's hash ([`JournalEntry::text_hash`]), and
/// 3 says no more of a text, so a text's entry stays at 2, which an editor from before binary documents reads.
pub const TEXT_JOURNAL_VERSION: u32 = 2;
/// The versions an entry may say: 1, the first, had no hash of its text, 2 no binary documents and 3 no changes
/// after it; all still read, a text's at 3 too.
const READS_VERSIONS: [u32; 6] =
    [1, 2, BINARY_JOURNAL_VERSION, JOURNAL_VERSION, LAYER_MOVE_VERSION, PARTIAL_MOVE_VERSION];
/// How many changes a version 4 entry takes before it's written whole again, so a gesture held for minutes
/// leaves a file a reader goes through quickly: on the district walk's zone (3.9 MB), at most one whole write each
/// 256 frames, about four seconds of a drag at 60 frames a second.
pub const CHANGES_BEFORE_WHOLE: u32 = 256;
/// What begins each change after a version 4 entry, which then says its payload's length and blake3 hash in hex
/// and a line's end. An entry's own text can't hold it: RON writes a string's line ends as `\n`.
const CHANGE_MARK: &str = "\n#change ";
/// What an entry's file name ends with.
const ENTRY_SUFFIX: &str = ".journal.ron";
/// What the file of a binary document's bytes beside its entry ends with.
const BYTES_SUFFIX: &str = ".journal.bytes";
/// The file a session's lock is held on.
const LOCK: &str = "session.lock";
/// How long before a new session's start a session with no lock was last touched, for it to be one killed
/// while it was being made, never one being made now: its folder goes. Made takes well under a millisecond.
pub const STALE_MAKING: Duration = Duration::from_secs(60);
/// How many names a new session tries. Each one taken is a session that ran with this process's ID before.
const SESSION_NAMES: u32 = 1024;

/// One document's unsaved text, as a journal keeps it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalEntry {
    /// [`TEXT_JOURNAL_VERSION`] for a text's, [`JOURNAL_VERSION`] for a text's written while a gesture is under
    /// way, [`BINARY_JOURNAL_VERSION`] for a binary document's, [`LAYER_MOVE_VERSION`] for linked moves,
    /// [`PARTIAL_MOVE_VERSION`] for a partially saved move.
    pub version: u32,
    /// The document's ID, from its sidecar.
    pub id: AssetId,
    /// Where its file was, as near as text can say a path that isn't UTF-8: its ID finds the file.
    #[serde(serialize_with = "path_as_text")]
    pub path: PathBuf,
    /// The blake3 hash, in hex, of the bytes the file held when its edits began: what says whether the file
    /// has moved on since.
    pub disk: String,
    /// The text, whole. Empty for a binary document, whose bytes are beside the entry.
    pub text: String,
    /// The blake3 hash, in hex, of the text: a version 2 entry whose text doesn't have it doesn't read, so a
    /// text changed on disk is never taken back. Version 1 entries have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_hash: Option<String>,
    pub unsaved: Unsaved,
    /// A layer move can have a different undo position in each file. Older entries have no links.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) moves: Vec<LayerMove>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LayerMove {
    pub key: AssetId,
    pub members: Vec<AssetId>,
    /// Still needed for joint undo, but these members no longer need an offer to finish saving.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub saved: Vec<AssetId>,
    pub at: Option<usize>,
}

impl LayerMove {
    pub(crate) fn pending(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.members.iter().copied().filter(|id| !self.saved.contains(id))
    }
}

/// What a journal knows of the edits between the file's bytes and an entry's text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unsaved {
    /// History's steps past the last save, oldest first, a gesture under way the last of them: undoing them
    /// from the text gives the bytes the hash names, and a rebase lays them on a file that moved on.
    Steps(Vec<HistoryStep>),
    /// History couldn't say which edits weren't saved (after an undo past a save and a new edit, say), so this
    /// is the text they were made over, whole, and a rebase lays nothing back.
    Over(String),
    /// A binary document's (from version 3): its bytes are whole in a file beside the entry, which this, their
    /// blake3 hash in hex, names ([`Offer::bytes`]). Nothing is laid back by range on a file that moved on.
    Bytes(String),
}

impl JournalEntry {
    /// The entry for a document's text and what its history says.
    #[must_use]
    pub fn new(
        id: AssetId,
        path: PathBuf,
        disk: &[u8],
        text: String,
        steps: Option<Vec<HistoryStep>>,
    ) -> Self {
        let unsaved = match steps {
            Some(steps) => Unsaved::Steps(steps),
            None => Unsaved::Over(String::from_utf8_lossy(disk).into_owned()),
        };
        let text_hash = Some(hash_of(text.as_bytes()));
        Self {
            version: TEXT_JOURNAL_VERSION,
            id,
            path,
            disk: hash_of(disk),
            text,
            text_hash,
            unsaved,
            moves: Vec::new(),
        }
    }

    /// The entry for a binary document's `bytes`, over `disk`, the bytes its file held when its edits began: the
    /// bytes themselves go beside it ([`Journal::write`]).
    #[must_use]
    pub fn binary(id: AssetId, path: PathBuf, disk: &[u8], bytes: &[u8]) -> Self {
        let text = String::new();
        let text_hash = Some(hash_of(text.as_bytes()));
        let unsaved = Unsaved::Bytes(hash_of(bytes));
        Self {
            version: BINARY_JOURNAL_VERSION,
            id,
            path,
            disk: hash_of(disk),
            text,
            text_hash,
            unsaved,
            moves: Vec::new(),
        }
    }

    /// The name of the file beside it that holds a binary document's bytes, by their hash: `None` for a text's.
    #[must_use]
    pub fn bytes_file_name(&self) -> Option<String> {
        match &self.unsaved {
            Unsaved::Bytes(hash) => Some(format!("{}.{hash}{BYTES_SUFFIX}", self.id)),
            Unsaved::Steps(_) | Unsaved::Over(_) => None,
        }
    }

    /// Reads an entry's file, with the last of the changes after it that lays laid on it (version 4): the entry as
    /// the last frame that reached the file left it. One of a version this editor doesn't read, with anything it
    /// doesn't know, or (from version 2) whose text doesn't have the hash it holds, is refused. [`Self::read`] says
    /// which changes were passed over.
    pub fn parse(file: &str) -> Result<Self, String> {
        Self::read(file).map(|(entry, _)| entry)
    }

    /// [`Self::parse`], with why each change that was whole and had its hash but was passed over didn't lay: a
    /// writer's fault, never a kill's, so the entry comes back as the last change before it that lays left it (or
    /// as written whole, if none does), and what was passed over is for a person to see. A torn change, from a
    /// kill mid-append, and what follows it read as none, and say nothing.
    pub fn read(file: &str) -> Result<(Self, Vec<String>), String> {
        Self::read_bytes(file.as_bytes())
    }

    /// A kill can split a UTF-8 character, even when every earlier frame is intact. Only decode
    /// the whole entry and the payloads whose complete bytes reached the file.
    fn read_bytes(file: &[u8]) -> Result<(Self, Vec<String>), String> {
        let mark = CHANGE_MARK.as_bytes();
        let start = file.windows(mark.len()).position(|part| part == mark).unwrap_or_else(|| {
            // A kill during the very first marker can leave only its prefix.
            (2..mark.len()).find(|&n| file.ends_with(&mark[..n])).map_or(file.len(), |n| file.len() - n)
        });
        let (whole, changes) = file.split_at(start);
        let entry = Self::parse_whole(str::from_utf8(whole).map_err(|error| error.to_string())?)?;
        if !changes.is_empty()
            && (entry.version < JOURNAL_VERSION || !matches!(entry.unsaved, Unsaved::Steps(_)))
        {
            return Err(format!(
                "a version {} entry with changes after it, which require version {JOURNAL_VERSION} or later and steps",
                entry.version
            ));
        }
        let mut passed_over = Vec::new();
        for (at, payload) in JournalChange::intact_in(changes).into_iter().enumerate().rev() {
            match ron::de::from_bytes(payload)
                .map_err(|error| error.to_string())
                .and_then(|change| entry.laid(change))
            {
                Ok(laid) => return Ok((laid, passed_over)),
                Err(why) => {
                    passed_over.push(format!("its change {} doesn't lay, and was passed over: {why}", at + 1))
                }
            }
        }
        Ok((entry, passed_over))
    }

    /// A version 4 entry with a change laid on it: its steps from the change's `from` on are undone from its text,
    /// and the change's done in their place.
    fn laid(&self, change: JournalChange) -> Result<Self, String> {
        let Unsaved::Steps(steps) = &self.unsaved else {
            return Err("a change after an entry with no steps".to_owned());
        };
        if change.from > steps.len() {
            return Err(format!("a change from step {} of an entry of {}", change.from, steps.len()));
        }
        let mut text = self.text.clone();
        for step in steps[change.from..].iter().rev() {
            text = step
                .change
                .undo(&text)
                .ok_or_else(|| format!("its step `{}` doesn't undo from its text", step.label))?;
        }
        for step in &change.steps {
            text = step
                .change
                .redo(&text)
                .ok_or_else(|| format!("its change's step `{}` doesn't lay on its text", step.label))?;
        }
        let mut steps = steps[..change.from].to_vec();
        steps.extend(change.steps);
        let text_hash = Some(hash_of(text.as_bytes()));
        Ok(Self {
            version: self.version,
            id: self.id,
            path: self.path.clone(),
            disk: self.disk.clone(),
            text,
            text_hash,
            unsaved: Unsaved::Steps(steps),
            moves: self.moves.clone(),
        })
    }

    /// Reads an entry's text, with no changes after it.
    fn parse_whole(text: &str) -> Result<Self, String> {
        /// Only the version, passing over the rest. It's read first, so an entry of a later version is refused as
        /// that, not by the first field it has that this editor doesn't know.
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        let refuse = |version| {
            format!(
                "an entry of version {version}, where this editor reads versions 1 to {PARTIAL_MOVE_VERSION}"
            )
        };
        if let Ok(Version { version }) = ron::from_str(text)
            && !READS_VERSIONS.contains(&version)
        {
            return Err(refuse(version));
        }
        let entry: Self = ron::from_str(text).map_err(|error| error.to_string())?;
        match (entry.version, &entry.text_hash) {
            (1, None) => {}
            (1, Some(_)) => {
                return Err("a version 1 entry with a hash of its text, which only 2 has".to_owned());
            }
            (2..=PARTIAL_MOVE_VERSION, Some(hash)) if *hash == hash_of(entry.text.as_bytes()) => {}
            (2..=PARTIAL_MOVE_VERSION, Some(_)) => {
                return Err("its text doesn't have the hash it holds".to_owned());
            }
            (version @ 2..=PARTIAL_MOVE_VERSION, None) => {
                return Err(format!("a version {version} entry with no hash of its text"));
            }
            (version, _) => return Err(refuse(version)),
        }
        if entry.version == JOURNAL_VERSION && !matches!(entry.unsaved, Unsaved::Steps(_)) {
            return Err(format!("a version {JOURNAL_VERSION} entry is a gesture's, with steps"));
        }
        if (entry.version >= LAYER_MOVE_VERSION) == entry.moves.is_empty() {
            return Err(format!("layer moves require a version {LAYER_MOVE_VERSION} or later entry"));
        }
        if (entry.version == PARTIAL_MOVE_VERSION) != entry.moves.iter().any(|part| !part.saved.is_empty()) {
            return Err(format!("a partially saved move requires a version {PARTIAL_MOVE_VERSION} entry"));
        }
        if let Unsaved::Bytes(hash) = &entry.unsaved {
            if entry.version != BINARY_JOURNAL_VERSION {
                return Err(format!(
                    "a version {} entry of a binary document, which only {BINARY_JOURNAL_VERSION} has",
                    entry.version
                ));
            }
            if !entry.text.is_empty() {
                return Err("a binary document's entry with a text".to_owned());
            }
            if hash.len() != 64 || !hash.bytes().all(|digit| digit.is_ascii_hexdigit()) {
                return Err("a binary document's entry whose bytes' hash isn't one".to_owned());
            }
        }
        Ok(entry)
    }

    /// The entry's text, as its file holds it.
    #[must_use]
    pub fn to_text(&self) -> String {
        ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default()).expect("an entry is plain data")
    }

    /// Whether its text has its own hash, if it holds one (from version 2).
    pub fn check_text(&self) -> Result<(), String> {
        match &self.text_hash {
            Some(hash) if *hash != hash_of(self.text.as_bytes()) => {
                Err("its text doesn't have the hash it holds".to_owned())
            }
            _ => Ok(()),
        }
    }

    /// The bytes its edits were made over, got back from its text and its steps, if they agree with the hash
    /// it holds, and the text with its own hash if it holds one ([`Self::check_text`]). Text made over a file that
    /// isn't UTF-8 text has none to give: [`Unsaved::Over`] keeps those bytes only as a lossy text.
    pub fn base(&self) -> Result<String, String> {
        self.check_text()?;
        let base = match &self.unsaved {
            Unsaved::Steps(steps) => {
                let mut text = self.text.clone();
                for step in steps.iter().rev() {
                    text = step
                        .change
                        .undo(&text)
                        .ok_or_else(|| format!("its step `{}` doesn't undo from its text", step.label))?;
                }
                text
            }
            Unsaved::Over(base) => base.clone(),
            Unsaved::Bytes(_) => return Err("it's a binary document's, with no text to edit over".to_owned()),
        };
        if hash_of(base.as_bytes()) != self.disk {
            return Err("what its edits were made over doesn't have the hash it holds".to_owned());
        }
        Ok(base)
    }
}

/// The blake3 hash of `bytes`, in hex.
#[must_use]
pub fn hash_of(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

/// What a frame of a gesture appends to a version 4 entry's file (M6 T12f): the entry's steps from `from` on (the
/// gesture as it stood when the entry was written whole, if it had changed the text by then) give way to `steps`
/// (the gesture as it stands now, if it has). Each is laid on the entry as it was written whole, never on the
/// change before it, so the last one whole is the entry now, and one lost leaves the one before it standing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JournalChange {
    /// How many of the entry's steps stand: those before the gesture.
    pub from: usize,
    /// The gesture as the step it would end as, or none if it hasn't changed the text.
    pub steps: Vec<HistoryStep>,
}

impl JournalChange {
    /// The bytes it appends: [`CHANGE_MARK`], its payload's length and hash, a line's end, and the payload.
    fn framed(&self) -> String {
        let payload = ron::to_string(self).expect("a change is plain data");
        format!("{CHANGE_MARK}{} {}\n{payload}", payload.len(), hash_of(payload.as_bytes()))
    }

    /// The payloads of the changes framed in `changes` that are whole and have their hash, oldest first: what they
    /// say is read by [`JournalEntry::read`]. One whose frame is cut short, or whose payload doesn't have its hash,
    /// is a torn append and ends them.
    fn intact_in(mut changes: &[u8]) -> Vec<&[u8]> {
        let mut intact = Vec::new();
        while let Some(rest) = changes.strip_prefix(CHANGE_MARK.as_bytes()) {
            let Some(end) = rest.iter().position(|byte| *byte == b'\n') else { break };
            let Ok(header) = str::from_utf8(&rest[..end]) else { break };
            let rest = &rest[end + 1..];
            let Some((length, hash)) = header.split_once(' ') else { break };
            let Some(payload) = length.parse().ok().and_then(|length: usize| rest.get(..length)) else {
                break;
            };
            if hash_of(payload) != hash {
                break;
            }
            intact.push(payload);
            changes = &rest[payload.len()..];
        }
        intact
    }
}

/// Unsaved text from a session that ended without closing, waiting for a person to take it or let it go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Offer {
    pub entry: JournalEntry,
    /// Identifies this copy across a restart or a recording, even if another session edited the same file.
    pub key: String,
    /// When the last write reached this entry, if the filesystem can say.
    pub modified: Option<SystemTime>,
    /// The entry's file.
    file: PathBuf,
    /// The hash of the bytes beside it as they were when it was listed, if they could be read: a power cut can
    /// leave them damaged already.
    bytes_found: Option<String>,
}

impl Offer {
    fn read(file: &Path) -> Result<(Self, Vec<String>), String> {
        let bytes = fs::read(file).map_err(|error| error.to_string())?;
        let (entry, passed_over) = JournalEntry::read_bytes(&bytes)?;
        let key = Self::key_for(file, &bytes);
        let modified = fs::metadata(file).and_then(|m| m.modified()).ok();
        let mut offer = Self { entry, key, modified, file: file.to_owned(), bytes_found: None };
        offer.bytes_found = offer.hash_beside();
        Ok((offer, passed_over))
    }

    fn key_for(file: &Path, bytes: &[u8]) -> String {
        // Session names can be reused. Bind the choice to the file name and its contents too,
        // so replaying an old discard can't delete a later edit. Never use a script key as a path.
        let name = file.parent().and_then(Path::file_name).unwrap_or_default();
        let mut hash = blake3::Hasher::new();
        hash.update(name.as_encoded_bytes());
        hash.update(&[0]);
        hash.update(file.file_name().unwrap_or_default().as_encoded_bytes());
        hash.update(&[0]);
        hash.update(bytes);
        format!("{}:{}", name.to_string_lossy(), hash.finalize().to_hex())
    }

    /// The lock coordinates editors, but someone may have replaced the entry by hand
    /// since it was listed. Check again before acting on this choice.
    pub fn check_file(&self) -> io::Result<()> {
        if Self::key_for(&self.file, &fs::read(&self.file)?) != self.key {
            return Err(io::Error::other(format!("{} changed since it was offered", self.file.display())));
        }
        Ok(())
    }

    /// A binary document's bytes, from the file beside its entry, if they have the hash the entry holds.
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        let Unsaved::Bytes(hash) = &self.entry.unsaved else {
            return Err("it's a text's entry, with no bytes beside it".to_owned());
        };
        let beside = self.bytes_file().expect("a binary document's");
        let bytes = fs::read(&beside).map_err(|error| format!("{}: {error}", beside.display()))?;
        if hash_of(&bytes) != *hash {
            return Err(format!("{}: its bytes don't have the hash its entry holds", beside.display()));
        }
        Ok(bytes)
    }

    /// The hash of what the file of its bytes holds now, if it can be read.
    fn hash_beside(&self) -> Option<String> {
        fs::read(self.bytes_file()?).ok().map(|bytes| hash_of(&bytes))
    }

    /// The file of its bytes, for a binary document's.
    fn bytes_file(&self) -> Option<PathBuf> {
        Some(self.file.with_file_name(self.entry.bytes_file_name()?))
    }
}

/// What a journal has done, for a panel and a log (R9): the editor logs [`Self::counters`] when its session
/// closes. The plan's row is one write a step: a step that changes no document's text writes nothing, an editor
/// writes once a frame at most, however many steps the frame took, and a gesture's frames append changes, its
/// entry written whole at its first frame, its end and at most once each [`CHANGES_BEFORE_WHOLE`] changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JournalStats {
    /// Entries written whole since it opened.
    pub writes: u64,
    /// Changes appended to entries since it opened (M6 T12f).
    pub changes: u64,
    /// The bytes of both.
    pub bytes: u64,
    /// Entries whose write failed since it opened: each one tried.
    pub failed: u64,
    /// Entries this session holds now.
    pub entries: usize,
    /// Offers not yet taken or let go.
    pub offers: usize,
}

/// [`JournalStats::writes`] by name.
pub const JOURNAL_WRITES: &str = "editor.journal_writes";
/// [`JournalStats::changes`] by name.
pub const JOURNAL_CHANGES: &str = "editor.journal_changes";
/// [`JournalStats::bytes`] by name.
pub const JOURNAL_BYTES: &str = "editor.journal_bytes";

impl JournalStats {
    /// The counters by name.
    #[must_use]
    pub const fn counters(&self) -> [(&'static str, u64); 3] {
        [(JOURNAL_WRITES, self.writes), (JOURNAL_CHANGES, self.changes), (JOURNAL_BYTES, self.bytes)]
    }
}

/// What a session last wrote of a document.
#[derive(Clone, Debug)]
struct Written {
    path: PathBuf,
    revision: u64,
    moves: Vec<LayerMove>,
    /// A binary document's bytes, beside its entry.
    bytes: Option<PathBuf>,
    /// A text's entry written whole while a gesture was under way, which takes changes.
    appending: Option<Appending>,
}

/// A version 4 entry that changes are appended to.
#[derive(Clone, Copy, Debug)]
struct Appending {
    /// Where the document's history stood short of the gesture when the entry was written whole: a change is
    /// appended only while it still stands there.
    mark: UnsavedMark,
    /// Changes appended since.
    changes: u32,
    /// Their bytes, which may not come to more than the entry's own.
    appended: u64,
    /// The entry's bytes, written whole.
    whole: u64,
}

impl Appending {
    /// Whether a change may go after the entry, the document's history standing at `mark` now.
    fn takes(&self, mark: Option<UnsavedMark>) -> bool {
        mark == Some(self.mark) && self.changes < CHANGES_BEFORE_WHOLE
    }

    /// Whether `framed` more bytes keep the changes to no more than the entry's own.
    const fn has_room(&self, framed: usize) -> bool {
        self.appended + framed as u64 <= self.whole
    }
}

/// The lock on a session's folder, held until it's dropped. It's unlocked then, not only closed: a child process
/// started meanwhile has a copy of every file open here until its own program runs, and one copy keeps a lock.
#[derive(Debug)]
struct SessionLock(File);

impl SessionLock {
    fn hold(file: File) -> Result<Self, TryLockError> {
        file.try_lock()?;
        Ok(Self(file))
    }
}

impl Drop for SessionLock {
    fn drop(&mut self) {
        // Closing it, next, lets go of it too, but for such a copy.
        let _ = self.0.unlock();
    }
}

/// One editor's session of the journal.
#[derive(Debug)]
pub struct Journal {
    /// This session's folder.
    session: PathBuf,
    /// Held while it runs: what tells another editor this session hasn't ended.
    _lock: SessionLock,
    /// The locks of the ended sessions whose entries it offers, by their folders.
    adopted: BTreeMap<PathBuf, SessionLock>,
    offers: Vec<Offer>,
    /// Entries it couldn't read, each with why, and changes of entries it offers that it passed over: left where
    /// they are for a person to look at.
    unreadable: Vec<String>,
    /// What it last wrote of each document: its path, its bytes' revision ([`crate::Document::revision`]), and for
    /// a binary document the file its bytes are in.
    written: BTreeMap<AssetId, Written>,
    /// Retire the original offer once this session has kept or settled its document.
    transfers: BTreeMap<AssetId, String>,
    /// Payloads whose descriptors are already gone or replaced. An undo can reuse a payload's hash.
    unused_bytes: BTreeMap<PathBuf, AssetId>,
    writes: u64,
    changes: u64,
    failed: u64,
    bytes: u64,
}

impl Journal {
    /// Starts a session under `root`, and offers what the sessions there that ended without closing kept.
    pub fn open(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let session = new_session(root)?;
        // Locked under a hidden name and only then named, so an editor starting meanwhile never finds this
        // session's lock unheld: one with no lock is being made, and it leaves that alone.
        let making = session.join(format!(".{LOCK}.new"));
        let lock = SessionLock::hold(File::create(&making)?).map_err(|error| match error {
            TryLockError::Error(error) => error,
            TryLockError::WouldBlock => io::Error::other("a new session's lock is held already"),
        })?;
        // When this one was made, by the file system's clock, which is what the others' times are by.
        let made = lock.0.metadata()?.modified().ok();
        fs::rename(&making, session.join(LOCK))?;
        let mut journal = Self {
            session,
            _lock: lock,
            adopted: BTreeMap::new(),
            offers: Vec::new(),
            unreadable: Vec::new(),
            written: BTreeMap::new(),
            transfers: BTreeMap::new(),
            unused_bytes: BTreeMap::new(),
            writes: 0,
            changes: 0,
            failed: 0,
            bytes: 0,
        };
        let mut sessions: Vec<PathBuf> = fs::read_dir(root)?
            .filter_map(|dir| dir.ok().map(|dir| dir.path()))
            .filter(|dir| dir.is_dir() && *dir != journal.session)
            .collect();
        sessions.sort();
        for session in sessions {
            journal.adopt(&session, made);
        }
        Ok(journal)
    }

    /// Offers what an ended session kept, holding its lock while it does. A session whose lock is held is
    /// running; one with none was killed before it made it, and holds nothing.
    fn adopt(&mut self, session: &Path, made: Option<SystemTime>) {
        let lock = match fs::OpenOptions::new().write(true).open(session.join(LOCK)) {
            Ok(lock) => lock,
            // Killed between making its folder and its lock, or being made just now: either way it holds
            // nothing yet. One being made is its own editor's; one killed long since goes.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Some(made) = made {
                    sweep_if_killed_making(session, made);
                }
                return;
            }
            Err(error) => {
                self.unreadable.push(format!("{}: {error}", session.display()));
                return;
            }
        };
        let Ok(lock) = SessionLock::hold(lock) else { return };
        for file in entries_in(session) {
            match Offer::read(&file) {
                Ok((offer, passed_over)) => {
                    let named = passed_over.into_iter().map(|why| format!("{}: {why}", file.display()));
                    self.unreadable.extend(named);
                    self.offers.push(offer);
                }
                Err(why) => self.unreadable.push(format!("{}: {why}", file.display())),
            }
        }
        self.adopted.insert(session.to_owned(), lock);
        self.let_go_of_ended(session);
    }

    /// This session's folder.
    #[must_use]
    pub fn session(&self) -> &Path {
        &self.session
    }

    /// What ended sessions kept, not yet taken or let go.
    #[must_use]
    pub fn offers(&self) -> &[Offer] {
        &self.offers
    }

    /// The only offer at `path`, or none if there isn't one or the path is ambiguous.
    #[must_use]
    pub fn offer(&self, path: &Path) -> Option<&Offer> {
        self.unique_offer(path).ok().flatten()
    }

    /// Like [`Self::offer`], naming the choices on ambiguity.
    pub fn unique_offer(&self, path: &Path) -> io::Result<Option<&Offer>> {
        let matches: Vec<_> = self.offers.iter().filter(|offer| same_path(&offer.entry.path, path)).collect();
        match matches.as_slice() {
            [] => Ok(None),
            [only] => Ok(Some(*only)),
            _ => {
                let keys = matches.iter().map(|offer| offer.key.as_str()).collect::<Vec<_>>().join(", ");
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "{}: ambiguous recovery path, choose a journal offer by key: {keys}",
                        path.display()
                    ),
                ))
            }
        }
    }

    /// The exact stopped session and entry selected, with no fallback to another copy.
    #[must_use]
    pub fn by_key(&self, key: &str) -> Option<&Offer> {
        self.offers.iter().find(|offer| offer.key == key)
    }

    /// Entries it couldn't read, and changes of those it offers that it passed over, each with why.
    #[must_use]
    pub fn unreadable(&self) -> &[String] {
        &self.unreadable
    }

    /// Lets go of the offer of the document that was at `path`: its entry's file goes. `false` if there's no
    /// such offer.
    pub fn forget(&mut self, path: &Path) -> io::Result<bool> {
        let Some(offer) = self.unique_offer(path)? else { return Ok(false) };
        self.forget_offer(&offer.key.clone())
    }

    /// Lets go of just the offer with this key. A stale key leaves every offer untouched.
    pub fn forget_offer(&mut self, key: &str) -> io::Result<bool> {
        let Some(at) = self.offers.iter().position(|offer| offer.key == key) else {
            return Ok(false);
        };
        let offer = &self.offers[at];
        let payload = offer.bytes_file();
        // What's gone already can't be a later edit, and would otherwise be offered for good.
        // Nor can bytes that were already damaged when they were offered, if they're the same ones still.
        if payload.as_ref().is_some_and(|file| !is_gone(file)) {
            let beside = offer.hash_beside();
            if beside.is_none() || beside != offer.bytes_found {
                offer.bytes().map_err(io::Error::other)?;
            }
        }
        if !is_gone(&offer.file) {
            offer.check_file()?;
            fs::remove_file(&offer.file)?;
        }
        let offer = self.offers.remove(at);
        // The descriptor is gone. Any unreferenced payload we can't unlink goes with its
        // session when the last offer retires. Never queue a retry after releasing the lock.
        if let Some(file) = payload
            && !self.offers.iter().any(|other| other.bytes_file().as_ref() == Some(&file))
        {
            let _ = fs::remove_file(file);
        }
        if let Some(session) = offer.file.parent() {
            self.let_go_of_ended(session);
        }
        Ok(true)
    }

    /// An ended session whose offers are all taken or let go goes, with its lock.
    fn let_go_of_ended(&mut self, session: &Path) {
        if self.offers.iter().any(|offer| offer.file.parent() == Some(session)) {
            return;
        }
        // Its lock goes first, since a file held open can't always be deleted. Another editor may adopt it in
        // between, find it as empty and take it away too, which comes to the same.
        if self.adopted.remove(session).is_some() && entries_in(session).is_empty() {
            let _ = fs::remove_dir_all(session);
        }
    }

    /// Call after taking an offer into the document set. The original stays until [`Self::write`]
    /// has kept the new copy or the document is already clean.
    pub fn took(&mut self, offer: &Offer) {
        self.transfers.insert(offer.entry.id, offer.key.clone());
    }

    /// Writes an entry for each document in `documents` whose path or bytes changed since it last did, and
    /// takes this session's entry away for each that's saved, settled or closed. While only a gesture under way has
    /// moved since a text's entry was written whole, its change is appended instead (M6 T12f); when the gesture
    /// ends, the entry is written whole again. What failed is returned, and is tried again on the next call.
    pub fn write(&mut self, documents: &DocumentSet) -> Vec<(AssetId, io::Error)> {
        let mut failed = Vec::new();
        let mut kept = BTreeMap::new();
        let mut written = std::mem::take(&mut self.written);
        for id in documents.ids() {
            let (Some(path), Some(document)) = (documents.path(id), documents.file(id)) else { continue };
            if !document.is_dirty() && !documents.bridges_moves(id) {
                // Hold the last recovery while a gesture passes through the saved value,
                // in case the gesture is cancelled and the next write fails.
                if document.in_gesture()
                    && documents.pending_recovery(id)
                    && let Some(stamp) = written.remove(&id)
                {
                    kept.insert(id, stamp);
                }
                continue;
            }
            // By its revision, which every change of its bytes takes anew: no entry is made or hashed to pass over a
            // document that hasn't changed, however large. (`is_dirty`, above, is a text's compare with the file's
            // bytes, one a frame, and a binary document's count.)
            let revision = document.revision();
            let in_gesture = document.in_gesture();
            if let Some(mut stamp) = written.remove(&id) {
                // A gesture that ended after changes were appended is written whole, though its end changed no text.
                let ended = !in_gesture && stamp.appending.is_some_and(|appending| appending.changes > 0);
                // A layer move can gain a participant during a gesture, or lose one already saved,
                // without this document's bytes changing. Appended frames carry no move metadata.
                let same_moves = (stamp.moves.is_empty() && !documents.moving_layers())
                    || stamp.moves == documents.layer_moves(id);
                if stamp.path == path && stamp.revision == revision && !ended && same_moves {
                    kept.insert(id, stamp);
                    continue;
                }
                let text = document.as_text().filter(|_| stamp.path == path && in_gesture && same_moves);
                if let (Some(text), Some(appending)) = (text, &mut stamp.appending)
                    && appending.takes(text.unsaved_mark())
                {
                    let change = JournalChange {
                        from: appending.mark.steps(),
                        steps: text.gesture_step().into_iter().collect(),
                    };
                    let framed = change.framed();
                    if appending.has_room(framed.len()) {
                        match self.append(id, &framed) {
                            Ok(()) => {
                                appending.changes += 1;
                                appending.appended += framed.len() as u64;
                                stamp.revision = revision;
                            }
                            Err(error) => {
                                // A torn change would hide those after it: the next try writes the entry whole.
                                stamp.appending = None;
                                self.failed += 1;
                                failed.push((id, error));
                            }
                        }
                        kept.insert(id, stamp);
                        continue;
                    }
                }
                written.insert(id, stamp);
            }
            let Some(mut entry) = documents.journal_entry(id) else { continue };
            // A text's written while a gesture is under way takes the gesture's frames after it as changes.
            let mark = document
                .as_text()
                .filter(|_| in_gesture && matches!(entry.unsaved, Unsaved::Steps(_)))
                .and_then(|text| text.unsaved_mark());
            if mark.is_some() && entry.moves.is_empty() {
                entry.version = JOURNAL_VERSION;
            }
            match self.write_entry(&entry, document.bytes()) {
                Ok((bytes, whole)) => {
                    if let Some(old) = written.remove(&id).and_then(|stamp| stamp.bytes) {
                        self.unused_bytes.insert(old, id);
                    }
                    if let Some(current) = &bytes {
                        self.unused_bytes.remove(current);
                    }
                    let appending = mark.map(|mark| Appending { mark, changes: 0, appended: 0, whole });
                    kept.insert(
                        id,
                        Written { path: path.to_owned(), revision, moves: entry.moves, bytes, appending },
                    );
                }
                Err(error) => {
                    // What it last wrote of this one stays, which is older but still the document's.
                    if let Some(old) = written.remove(&id) {
                        kept.insert(id, old);
                    }
                    self.failed += 1;
                    failed.push((id, error));
                }
            }
        }
        for (id, mut stamp) in written {
            // As long as the descriptor could still be offered, keep its payload too. A new edit
            // can supersede this pending removal by replacing the entire entry on the next write.
            if let Err(error) = remove_if_present(&self.entry_file(id)) {
                stamp.appending = None;
                kept.insert(id, stamp);
                self.failed += 1;
                failed.push((id, error));
            } else if let Some(bytes) = stamp.bytes {
                self.unused_bytes.insert(bytes, id);
            }
        }
        self.written = kept;
        if !self.transfers.is_empty() {
            // A kill between two source writes can leave one part already saved. Its offer
            // still proves which move it belonged to until the other parts are taken too.
            let outstanding: BTreeSet<_> = self
                .offers
                .iter()
                .filter(|offer| {
                    self.transfers.get(&offer.entry.id) != Some(&offer.key)
                        || failed.iter().any(|(id, _)| *id == offer.entry.id)
                })
                .flat_map(|offer| &offer.entry.moves)
                .chain(self.written.values().flat_map(|stamp| &stamp.moves))
                .flat_map(|movement| movement.pending().map(move |member| (movement.key, member)))
                .collect();
            for (id, key) in std::mem::take(&mut self.transfers) {
                let still_needed = self.by_key(&key).is_some_and(|taken| {
                    taken.entry.moves.iter().any(|movement| {
                        outstanding.contains(&(movement.key, id))
                            && !self
                                .written
                                .get(&id)
                                .is_some_and(|stamp| stamp.moves.iter().any(|part| part.key == movement.key))
                    })
                });
                if still_needed || failed.iter().any(|(failed_id, _)| *failed_id == id) {
                    self.transfers.insert(id, key);
                } else if let Err(error) = self.forget_offer(&key) {
                    self.failed += 1;
                    failed.push((id, error));
                    self.transfers.insert(id, key);
                }
            }
        }
        self.unused_bytes.retain(|file, id| {
            if let Err(error) = remove_if_present(file) {
                self.failed += 1;
                failed.push((*id, error));
                true
            } else {
                false
            }
        });
        failed
    }

    /// Appends a change, framed, to a version 4 entry's file. It isn't flushed to the disk either: a kill can cut it
    /// short, which a reader takes as no change.
    fn append(&mut self, id: AssetId, framed: &str) -> io::Result<()> {
        let mut file = fs::OpenOptions::new().append(true).open(self.entry_file(id))?;
        file.write_all(framed.as_bytes())?;
        self.changes += 1;
        self.bytes += framed.len() as u64;
        Ok(())
    }

    /// Writes one entry, and for a binary document its `bytes` beside it first: the file they're in, if they are,
    /// and the entry's own bytes.
    fn write_entry(&mut self, entry: &JournalEntry, bytes: &[u8]) -> io::Result<(Option<PathBuf>, u64)> {
        // Neither is flushed to the disk: the rename keeps each whole however the editor ends, which is what it's for.
        let beside = entry.bytes_file_name().map(|name| self.session.join(name));
        if let Some(beside) = &beside {
            Temporary::beside_bytes_unflushed(beside, bytes)?.replace(beside)?;
            self.bytes += bytes.len() as u64;
        }
        let text = entry.to_text();
        let file = self.entry_file(entry.id);
        Temporary::beside_unflushed(&file, &text)?.replace(&file)?;
        self.writes += 1;
        self.bytes += text.len() as u64;
        Ok((beside, text.len() as u64))
    }

    fn entry_file(&self, id: AssetId) -> PathBuf {
        self.session.join(format!("{id}{ENTRY_SUFFIX}"))
    }

    /// What it has done.
    #[must_use]
    pub fn stats(&self) -> JournalStats {
        JournalStats {
            writes: self.writes,
            changes: self.changes,
            failed: self.failed,
            bytes: self.bytes,
            entries: self.written.len(),
            offers: self.offers.len(),
        }
    }

    /// A headless run leaves unsaved recoveries for the next editor, even on success. Only changes
    /// belonging entirely to the script are transient. Dropping the journal releases all locks.
    pub fn close_script(self, documents: &DocumentSet) -> io::Result<()> {
        // Moving a recovered object can create a new entry in a previously clean layer.
        // Keep every connected part, even across a sequence of moves.
        let mut keep = BTreeSet::new();
        let mut pending: Vec<_> =
            self.written.keys().copied().filter(|id| documents.pending_recovery(*id)).collect();
        while let Some(id) = pending.pop() {
            if keep.insert(id) {
                for movement in &self.written[&id].moves {
                    pending.extend(movement.pending().filter(|member| {
                        self.written
                            .get(member)
                            .is_some_and(|stamp| stamp.moves.iter().any(|part| part.key == movement.key))
                    }));
                }
            }
        }
        if keep.is_empty() {
            return self.close();
        }
        for (id, stamp) in &self.written {
            if !keep.contains(id) {
                remove_if_present(&self.entry_file(*id))?;
                if let Some(file) = &stamp.bytes {
                    remove_if_present(file)?;
                }
            }
        }
        Ok(())
    }

    /// Ends the session as an editor that quits does, with nothing unsaved or having chosen to lose it: its
    /// folder goes. Offers not taken stay for the next editor. An editor that stops any other way, its
    /// journal dropped or its process killed, leaves its folder for the next to offer.
    pub fn close(self) -> io::Result<()> {
        let Self { session, _lock: lock, .. } = self;
        for entry in entries_in(&session) {
            fs::remove_file(entry)?;
        }
        // The lock goes before its file, for the reason [`Self::let_go_of_ended`] gives.
        drop(lock);
        match fs::remove_dir_all(&session) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// A folder of this process's own under `root`, made new.
fn new_session(root: &Path) -> io::Result<PathBuf> {
    for attempt in 0..SESSION_NAMES {
        let session = root.join(format!("{}-{attempt}", std::process::id()));
        match fs::create_dir(&session) {
            Ok(()) => return Ok(session),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no name left for a session"))
}

/// The entries in a session's folder, in name order. A temporary left by a kill mid-write is hidden, and
/// passed over.
/// Takes away a session with no lock if it holds nothing but the lock it was making, that lock isn't held, and
/// neither it nor the folder has been touched in the [`STALE_MAKING`] before `made`: an editor killed while it
/// made it. A lock that isn't held yet, made just now, is left for the editor about to hold it.
fn sweep_if_killed_making(session: &Path, made: SystemTime) {
    let making = session.join(format!(".{LOCK}.new"));
    let Ok(files) = fs::read_dir(session) else { return };
    if files.filter_map(Result::ok).any(|file| file.path() != making) {
        return;
    }
    let touched = |path: &Path| fs::metadata(path).and_then(|meta| meta.modified()).ok();
    let stale = |path: &Path| touched(path).is_some_and(|at| at + STALE_MAKING < made);
    if !stale(session) {
        return;
    }
    match File::options().write(true).open(&making) {
        Ok(lock) => {
            if !stale(&making) || SessionLock::hold(lock).is_err() {
                return;
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return,
    }
    // It holds nothing: one that won't go is tried again by the next editor to start.
    let _ = fs::remove_dir_all(session);
}

fn entries_in(session: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(session) else { return Vec::new() };
    let mut entries: Vec<PathBuf> = read
        .filter_map(|file| file.ok().map(|file| file.path()))
        .filter(|file| {
            file.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(ENTRY_SUFFIX) && !name.starts_with('.'))
        })
        .collect();
    entries.sort();
    entries
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Writes a path that isn't UTF-8 too, which `serde`'s own refuses: refusing would lose the text beside it.
fn path_as_text<S: Serializer>(path: &Path, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&path.to_string_lossy())
}

/// Whether nothing is at `path`: a path that can't be looked at isn't gone.
fn is_gone(path: &Path) -> bool {
    matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

fn same_path(a: &Path, b: &Path) -> bool {
    let absolute = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    a == b
        || absolute(a) == absolute(b)
        || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Change;

    /// As a child process has one until its own program runs.
    #[test]
    fn a_copy_of_its_lock_doesnt_keep_an_ended_session_running() {
        let root = std::env::temp_dir().join(format!("sapphire_journal_lock_copy_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let ended = Journal::open(&root).expect("a session");
        let (folder, copy) = (ended.session.clone(), ended._lock.0.try_clone().expect("a copy"));
        let running = Journal::open(&root).expect("beside it");
        assert!(folder.exists(), "it's running still");
        drop((ended, running));
        let next = Journal::open(&root).expect("after it");
        assert!(!folder.exists(), "it ended, and had nothing to offer");
        drop((next, copy));
        fs::remove_dir_all(&root).expect("cleaned up");
    }

    #[test]
    fn every_byte_cut_in_a_change_keeps_the_previous_frame() {
        let mut entry = JournalEntry::new(
            AssetId::from_bytes([1; 16]),
            "a.ron".into(),
            b"base",
            "base".into(),
            Some(Vec::new()),
        );
        entry.version = JOURNAL_VERSION;
        let mut file = entry.to_text().into_bytes();
        let mut previous = "base";
        for text in ["庭", "庭のサイズ"] {
            let change = JournalChange {
                from: 0,
                steps: vec![HistoryStep {
                    label: "編集".to_owned(),
                    change: Change::between("base", text),
                    records: Vec::new(),
                }],
            };
            let start = file.len();
            file.extend(change.framed().as_bytes());
            for end in start..=file.len() {
                let (read, warnings) = JournalEntry::read_bytes(&file[..end]).expect("recoverable");
                assert!(warnings.is_empty());
                assert_eq!(read.text, if end == file.len() { text } else { previous }, "end {end}");
                assert_eq!(read.base().expect("undo"), "base");
            }
            previous = text;
        }
        file[0] = 0xff;
        assert!(JournalEntry::read_bytes(&file).is_err(), "a corrupt whole entry is refused");
    }

    /// A folder's name needn't be UTF-8 on Linux, and its documents still open and edit.
    #[cfg(unix)]
    #[test]
    fn a_path_that_is_not_utf8_is_kept_as_near_as_text_can() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"/zones/caf\xe9")).join("a.moves.ron");
        let id = AssetId::from_bytes([1; 16]);
        let entry = JournalEntry::new(id, path, b"base", "edited".into(), None);
        let read = JournalEntry::parse(&entry.to_text()).expect("reads");
        assert_eq!(read.path, Path::new("/zones/caf\u{fffd}/a.moves.ron"));
        assert_eq!((read.id, read.text.as_str()), (id, "edited"));
    }
}
