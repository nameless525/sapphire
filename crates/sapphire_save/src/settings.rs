//! Settings: one RON file that always gives the game a value.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use sapphire_reflect::{TypePath, Versioned, stable_name};
use sapphire_serialize::{DocumentError, from_ron, to_ron};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::aside::{Aside, is_there, keep_aside, replace_unreadable};
use crate::lock::WriteLock;
use crate::salvage::{self, Entry};
use crate::{LOG_TARGET, Replace, Snapshot, check_name};

/// A game's settings: `<name>.ron` in a `sapphire_serialize` document, written whole.
///
/// A player edits this file, a build changes under it, and neither may cost them all their
/// settings or stop the game. So [`load`](Self::load) can't fail:
///
/// | The file | What the game gets |
/// |---|---|
/// | Is missing | `T::default()`. One that turns up before the first write is then like one that couldn't be read |
/// | Parses, at this version or an older one | Its value, upgraded by the type's [`Versioned`] chain |
/// | Has a field this version doesn't know | Its value, with that field ignored, and gone at the next write. Settings types don't deny unknown fields, unlike authored documents: a field a newer build wrote mustn't cost a downgrade the rest |
/// | Lacks a field | The field's default, if the type says `#[serde(default)]`; otherwise as for a line that won't parse |
/// | Won't parse: a bad line, a wrong type, a cut-off file, garbage, or a version newer than this build's | Every field that can still be read, and defaults for the rest. The file is copied to `<name>.ron.bad.<n>` with a log line, and replaced by what was read, so the next launch starts clean |
/// | Can't be read: another program has it open and doesn't share it, or its permissions don't let this one in | `T::default()`, and the file stays as it is. What a [`write`](Self::write) does then is in its docs |
///
/// Reading fields by name out of a damaged file can't run an older version's migration, so a
/// field that was renamed since keeps its default. A value that parses but makes no sense, a volume
/// of 900 say, is the game's to clamp.
///
/// A settings type should be a struct with named fields: nothing else has fields to read one at a
/// time, so a damaged file then gives the default, and a write over one that the launch hasn't read fails.
///
/// Clones are one launch's: what one of them didn't read, a write through any other knows of.
pub struct SettingsFile<T> {
    path: PathBuf,
    lock_path: PathBuf,
    replace: Replace,
    unread: Arc<Mutex<Option<Unread>>>,
    of: PhantomData<fn() -> T>,
}

impl<T> Clone for SettingsFile<T> {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            lock_path: self.lock_path.clone(),
            replace: self.replace.clone(),
            unread: self.unread.clone(),
            of: PhantomData,
        }
    }
}

/// What a launch that couldn't read its settings, or found none, knows of them. It went on from the defaults, which
/// aren't what the player has chosen if there's a file at the first write, so that lays only what this launch has
/// changed over what the file holds.
#[derive(Clone, Default)]
struct Unread {
    /// Another version's file, which the settings start from while they have none of their own.
    theirs: Option<PathBuf>,
    /// What ever differed from the defaults, by [`salvage::note_changes`], and what's been put back since too: the
    /// player chose that.
    changed: BTreeSet<String>,
    /// What the changes go over, as a document of this version, once a write has put them in the file.
    found: Option<String>,
}

/// The settings a load gave, and how it found them.
#[derive(Debug)]
pub struct LoadedSettings<T> {
    pub value: T,
    pub outcome: SettingsOutcome,
}

/// How a load found the settings file.
#[derive(Debug)]
pub enum SettingsOutcome {
    /// There was no file: the value is the default. The next [`SettingsFile::write`] looks whether there's one.
    Missing,
    /// The file was whole.
    Read,
    /// The file wouldn't parse, and has been replaced by the fields that could be read.
    Repaired {
        /// Where the damaged file went, unless it couldn't be copied.
        kept_aside: Option<PathBuf>,
        /// What the parser said of the whole file.
        error: String,
        /// The entries that were found and couldn't be read, by name.
        dropped: Vec<String>,
    },
    /// The file wouldn't parse, and was left as it was: the value is the fields that could be read
    /// ([`SettingsFile::read_only`]).
    Salvaged {
        /// What the parser said of the whole file.
        error: String,
        /// The entries that were found and couldn't be read, by name.
        dropped: Vec<String>,
    },
    /// The file couldn't be read at all, so it's left alone and the value is the default. The next
    /// [`SettingsFile::write`] looks at it again.
    Unreadable(io::Error),
}

impl<T: Versioned + Serialize + DeserializeOwned + TypePath + Default> SettingsFile<T> {
    /// The settings named `name` in `dir`. `replace` writes a file whole: an app passes
    /// `sapphire_platform::durable_replace`.
    ///
    /// # Panics
    ///
    /// If `name` isn't a plain file stem.
    pub fn new(
        dir: impl AsRef<Path>,
        name: &str,
        replace: impl Fn(&Path, &[u8]) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        check_name(name);
        let dir = dir.as_ref();
        Self {
            path: dir.join(format!("{name}.ron")),
            lock_path: dir.join(format!("{name}.lock")),
            replace: Arc::new(replace),
            unread: Arc::default(),
            of: PhantomData,
        }
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the settings, repairing the file if it needs it. See the type's docs for every case. A file it
    /// can't read at all is the caller's to log, who may try again.
    pub fn load(&self) -> LoadedSettings<T> {
        // Whole files can be read without exclusion. Once a repair is needed, reread under the
        // writer's lock: the source, aside and replacement must describe the same transaction.
        let mut lock = None;
        let loaded = loop {
            match read_whole(&self.path) {
                Ok(loaded) => break loaded,
                Err(Damaged { text, error }) if lock.is_some() => break self.repair(&text, &error),
                Err(_) => lock = Some(WriteLock::take(&self.lock_path)),
            }
        };
        // A file that turns up later, from a backup or another copy of the game, hasn't been read either.
        let unread = matches!(loaded.outcome, SettingsOutcome::Missing | SettingsOutcome::Unreadable(_));
        *self.unread() = unread.then(Unread::default);
        loaded
    }

    /// Reads the settings file at `path`, which belongs to another program or another version of this
    /// one, and leaves everything on disk as it was. It gives the value [`load`](Self::load) would, but
    /// repairs nothing, keeps nothing aside and makes no lock: a file that won't parse is
    /// [`SettingsOutcome::Salvaged`] and stays, byte for byte. One it can't read at all is the caller's to
    /// log, who may try again.
    pub fn read_only(path: &Path) -> LoadedSettings<T> {
        read_whole(path).unwrap_or_else(|Damaged { text, error }| {
            let (value, dropped) = salvage_fields::<T>(&text);
            tracing::warn!(
                target: LOG_TARGET,
                file = %path.display(),
                error,
                ?dropped,
                "the settings wouldn't parse; took what could be read and left the file alone"
            );
            LoadedSettings { value, outcome: SettingsOutcome::Salvaged { error, dropped } }
        })
    }

    /// For settings with no file yet that start from `theirs`, another version's, when
    /// [`read_only`](Self::read_only) couldn't read that one and this launch goes on from the defaults. The
    /// next [`write`](Self::write) looks at `theirs` again, unless the settings have a file by then, and lays
    /// this launch's changes over what it holds. If it still can't be read, that's logged and the settings
    /// start from the defaults, unless it's only held, which fails the write as the settings' own file does.
    /// `theirs` stays as it is.
    pub fn take_over_at_write(&self, theirs: &Path) {
        *self.unread() = Some(Unread { theirs: Some(theirs.to_owned()), ..Unread::default() });
    }

    /// Serializes `value` into plain bytes, for [`write`](Self::write) to put on disk later and
    /// elsewhere. After a file that couldn't be read or wasn't there, this is also what notes the changes, whether
    /// the snapshot is ever written or not.
    pub fn snapshot(&self, value: &T) -> Result<Snapshot<Self>, DocumentError> {
        let text = to_ron(value)?;
        let mut changed = BTreeSet::new();
        if let Some(unread) = &mut *self.unread() {
            let defaults = to_ron(&T::default())?;
            salvage::note_changes(&defaults, &text, &mut unread.changed);
            changed.clone_from(&unread.changed);
        }
        Ok(Snapshot { changed, ..Snapshot::new(text.into_bytes()) })
    }

    /// Replaces the file. Whatever goes wrong, the old file or the new one is there whole. It can
    /// stall for as long as the storage does: see the crate docs.
    ///
    /// After a [`load`](Self::load) that couldn't read the file or found none, the snapshot's value started from
    /// the defaults. So the first write looks again, and only what was changed since goes over what's there: a field,
    /// or in a group or a list of structs only the rows that were. A group's rows are its fields, and a list's are
    /// its structs, each by what its first field holds, as a remapped binding goes by its name. What was set and
    /// put back counts as changed. A choice that changes nothing can't be told from none, such as a reset of the
    /// bindings in a launch that hasn't remapped any: what the file holds stays.
    ///
    /// | The file now | What's written |
    /// |---|---|
    /// | Can be read | What it holds, with the changes over it. The file is copied to `<name>.ron.unread.<n>` first |
    /// | Is damaged | The same, once it's repaired as a load would, which copies it to `<name>.ron.bad.<n>` |
    /// | Is held: on Windows another program has it open and doesn't share it | Nothing. The write fails, the file stays, and the next write looks again |
    /// | Still can't be read | The snapshot, and the file is kept as `<name>.ron.unread.<n>`. If it can't be, it's as for one that's held |
    /// | Isn't there | The snapshot, and later ones as after a load that read the file |
    ///
    /// Later writes lay the changes over the same fields, without another look and with no more copies, of which
    /// the newest [`KEPT_UNREAD`](crate::KEPT_UNREAD) stay. They're for the player or a bug report: nothing reads them.
    ///
    /// The one moment with no file is when an unreadable one is replaced where there can be no hard link, and it has to
    /// be renamed first: on a volume without them, on Android, and on Linux for a file that's another user's.
    pub fn write(&self, snapshot: &Snapshot<Self>) -> io::Result<()> {
        let _lock = WriteLock::take(&self.lock_path);
        let unread = self.unread().clone();
        match unread {
            Some(Unread { theirs: None, found: None, .. }) if matches!(fs::exists(&self.path), Ok(false)) => {
                self.make(snapshot)
            }
            Some(unread) => self.write_unread(unread, snapshot),
            None => (self.replace)(&self.path, &snapshot.bytes),
        }
    }

    /// [`write`](Self::write), unless there's a file already, which stays: whether it wrote. Every copy of the
    /// game looks under the writer's lock, so of two that start together the second can't undo what the first
    /// has written since. To the next write that file is one that turned up, if [`load`](Self::load) found none, and
    /// whatever in `snapshot` isn't the default is among this launch's changes.
    pub fn create(&self, snapshot: &Snapshot<Self>) -> io::Result<bool> {
        let _lock = WriteLock::take(&self.lock_path);
        if fs::exists(&self.path)? {
            return Ok(false);
        }
        self.make(snapshot).map(|()| true)
    }

    /// Writes the file where there's none. What it holds is this launch's own then, so no later write looks at it.
    /// The caller holds the writer's lock.
    fn make(&self, snapshot: &Snapshot<Self>) -> io::Result<()> {
        let made = (self.replace)(&self.path, &snapshot.bytes);
        if is_there(&made, &self.path, &snapshot.bytes) {
            *self.unread() = None;
        }
        made
    }

    /// [`write`](Self::write) for a launch that hasn't read the file there. The caller holds the writer's lock.
    fn write_unread(&self, unread: Unread, snapshot: &Snapshot<Self>) -> io::Result<()> {
        let (found, unreadable) = match unread.found {
            Some(found) => (found, None),
            None => {
                let (value, unreadable) = self.look_again(unread.theirs.as_deref())?;
                (to_ron(&value).map_err(io::Error::other)?, unreadable)
            }
        };
        let text = lay_over(&found, snapshot)?;
        let written = match unreadable {
            Some(why) => replace_unreadable(&self.path, &why, text.as_bytes(), &*self.replace),
            None => (self.replace)(&self.path, text.as_bytes()),
        };
        if is_there(&written, &self.path, text.as_bytes())
            && let Some(unread) = &mut *self.unread()
        {
            unread.found = Some(found);
        }
        written
    }

    /// What the changes go over, and why the file can't be read, if it still can't: a write has to keep it aside,
    /// where one that can be read is kept aside here. An error is for a file that's only held, here or at `theirs`.
    fn look_again(&self, theirs: Option<&Path>) -> io::Result<(T, Option<io::Error>)> {
        let own = read_whole(&self.path).unwrap_or_else(|Damaged { text, error }| self.repair(&text, &error));
        match own.outcome {
            SettingsOutcome::Unreadable(error) if is_held(&error) => Err(error),
            SettingsOutcome::Unreadable(error) => Ok((own.value, Some(error))),
            SettingsOutcome::Read => {
                keep_aside(&self.path, Aside::Unread, "this launch started without it");
                Ok((own.value, None))
            }
            SettingsOutcome::Missing => {
                Ok((theirs.map_or_else(|| Ok(T::default()), Self::start_from)?, None))
            }
            // Its bytes are aside already.
            SettingsOutcome::Repaired { .. } | SettingsOutcome::Salvaged { .. } => Ok((own.value, None)),
        }
    }

    /// What another version's file holds, or the defaults if it can't be read, which is logged. An error is for
    /// one that's only held.
    fn start_from(path: &Path) -> io::Result<T> {
        let theirs = Self::read_only(path);
        if let SettingsOutcome::Unreadable(error) = theirs.outcome {
            if is_held(&error) {
                return Err(error);
            }
            tracing::error!(
                target: LOG_TARGET,
                file = %path.display(),
                %error,
                "still couldn't read the settings to start from, so they aren't taken over"
            );
        }
        Ok(theirs.value)
    }

    fn unread(&self) -> MutexGuard<'_, Option<Unread>> {
        self.unread.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes every field `text` still holds, keeps the file aside and replaces it with them.
    /// The caller holds the writer's lock, acquired before reading `text`.
    fn repair(&self, text: &str, error: &str) -> LoadedSettings<T> {
        let (value, dropped) = salvage_fields::<T>(text);
        tracing::warn!(
            target: LOG_TARGET,
            file = %self.path.display(),
            error,
            ?dropped,
            "the settings wouldn't parse; kept what could be read"
        );
        let kept_aside = keep_aside(&self.path, Aside::Damaged, error);
        // A failure here leaves the damaged file for the next launch to repair again: this launch
        // has its value either way.
        // Not by `snapshot`, which would take these fields for this launch's changes.
        match to_ron(&value) {
            Ok(text) => {
                if let Err(error) = (self.replace)(&self.path, text.as_bytes()) {
                    tracing::warn!(target: LOG_TARGET, file = %self.path.display(), %error, "couldn't write the repaired settings");
                }
            }
            Err(error) => {
                tracing::warn!(target: LOG_TARGET, file = %self.path.display(), %error, "couldn't serialize the repaired settings");
            }
        }
        LoadedSettings {
            value,
            outcome: SettingsOutcome::Repaired { kept_aside, error: error.to_owned(), dropped },
        }
    }
}

/// Whether a read failed only because another program has the file open and doesn't share it, or has locked a part
/// of it, and so ends: Windows' `ERROR_SHARING_VIOLATION` and `ERROR_LOCK_VIOLATION`.
fn is_held(error: &io::Error) -> bool {
    cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33))
}

/// A settings file that was read and won't parse.
struct Damaged {
    text: String,
    error: String,
}

/// What `path` holds, and nothing changed: only a file that needs salvaging is left to the caller.
fn read_whole<T: Versioned + DeserializeOwned + TypePath + Default>(
    path: &Path,
) -> Result<LoadedSettings<T>, Damaged> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(LoadedSettings { value: T::default(), outcome: SettingsOutcome::Missing });
        }
        Err(error) => {
            return Ok(LoadedSettings { value: T::default(), outcome: SettingsOutcome::Unreadable(error) });
        }
    };
    let error = match std::str::from_utf8(&bytes) {
        Ok(text) => match from_ron::<T>(text) {
            Ok(value) => return Ok(LoadedSettings { value, outcome: SettingsOutcome::Read }),
            Err(error) => error.to_string(),
        },
        Err(error) => error.to_string(),
    };
    Err(Damaged { text: String::from_utf8_lossy(&bytes).into_owned(), error })
}

/// The document `found`, with what `snapshot`'s launch has changed as `snapshot` has it.
fn lay_over<T: Versioned + Serialize + DeserializeOwned + TypePath>(
    found: &str,
    snapshot: &Snapshot<SettingsFile<T>>,
) -> io::Result<String> {
    let ours = std::str::from_utf8(&snapshot.bytes).map_err(io::Error::other)?;
    let laid = salvage::lay_over(found, ours, &snapshot.changed);
    let entries: Vec<_> = laid.iter().map(|(name, value)| Entry { name, value }).collect();
    from_ron::<T>(&document::<T>(&entries)).and_then(|value| to_ron(&value)).map_err(io::Error::other)
}

/// The defaults with every entry of `text` laid over them that leaves a readable `T`, and the names
/// of those that didn't.
fn salvage_fields<T: Versioned + Serialize + DeserializeOwned + TypePath + Default>(
    text: &str,
) -> (T, Vec<String>) {
    let Ok(defaults_text) = to_ron(&T::default()) else {
        return (T::default(), Vec::new());
    };
    let mut merged: Vec<Entry<'_>> = salvage::data_entries(&defaults_text);
    let mut dropped = Vec::new();
    merge_fields(&mut merged, &salvage::data_entries(text), &mut dropped, &mut |entries| {
        from_ron::<T>(&document::<T>(entries)).is_ok()
    });
    (from_ron::<T>(&document::<T>(&merged)).unwrap_or_default(), dropped)
}

/// Try a whole group at once, bisecting only groups with unreadable values or repeated names.
/// Always take the left group first so a later valid duplicate wins and a broken one is reported.
fn merge_fields<'a>(
    merged: &mut Vec<Entry<'a>>,
    group: &[Entry<'a>],
    dropped: &mut Vec<String>,
    valid: &mut impl FnMut(&[Entry<'a>]) -> bool,
) {
    if group.is_empty() {
        return;
    }
    let mut trial = merged.clone();
    // A present index points to an existing field. None marks a name already tried in this group.
    let mut positions: BTreeMap<_, _> =
        merged.iter().enumerate().map(|(i, entry)| (entry.name, Some(i))).collect();
    let distinct = group.iter().all(|&entry| {
        match positions.insert(entry.name, None) {
            Some(Some(at)) => trial[at] = entry,
            Some(None) => return false,
            None => trial.push(entry),
        }
        true
    });
    if distinct && valid(&trial) {
        *merged = trial;
    } else if let [entry] = group {
        dropped.push(entry.name.to_owned());
    } else {
        let (left, right) = group.split_at(group.len() / 2);
        merge_fields(merged, left, dropped, valid);
        merge_fields(merged, right, dropped, valid);
    }
}

/// A whole document at this build's version, holding `entries`.
fn document<T: Versioned + TypePath>(entries: &[Entry<'_>]) -> String {
    use std::fmt::Write as _;

    let mut text = format!("(type: \"{}\", version: {}, data: (\n", stable_name::<T>(), T::VERSION);
    for entry in entries {
        // A line of its own, so that a comment at the value's end can't hide the comma.
        let _ = writeln!(text, "{}: {}\n,", entry.name, entry.value);
    }
    text.push_str("))");
    text
}

#[cfg(test)]
mod tests;
