//! Settings: one RON file that always gives the game a value.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sapphire_reflect::{TypePath, Versioned, stable_name};
use sapphire_serialize::{DocumentError, from_ron, to_ron};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::aside::keep_aside;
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
/// | Is missing | `T::default()` |
/// | Parses, at this version or an older one | Its value, upgraded by the type's [`Versioned`] chain |
/// | Has a field this version doesn't know | Its value, with that field ignored, and gone at the next write. Settings types don't deny unknown fields, unlike authored documents: a field a newer build wrote mustn't cost a downgrade the rest |
/// | Lacks a field | The field's default, if the type says `#[serde(default)]`; otherwise as for a line that won't parse |
/// | Won't parse: a bad line, a wrong type, a cut-off file, garbage, or a version newer than this build's | Every field that can still be read, and defaults for the rest. The file is copied to `<name>.ron.bad.<n>` with a log line, and replaced by what was read, so the next launch starts clean |
///
/// Reading fields by name out of a damaged file can't run an older version's migration, so a
/// field that was renamed since keeps its default. A value that parses but makes no sense, a volume
/// of 900 say, is the game's to clamp.
///
/// A settings type should be a struct with named fields: nothing else has fields to read one at a
/// time, so a damaged file then gives the default.
pub struct SettingsFile<T> {
    path: PathBuf,
    lock_path: PathBuf,
    replace: Replace,
    of: PhantomData<fn() -> T>,
}

impl<T> Clone for SettingsFile<T> {
    fn clone(&self) -> Self {
        Self {
            path: self.path.clone(),
            lock_path: self.lock_path.clone(),
            replace: self.replace.clone(),
            of: PhantomData,
        }
    }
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
    /// There was no file: the value is the default.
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
    /// The file couldn't be read at all, so it's left alone and the value is the default. A write
    /// will still replace it.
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
            of: PhantomData,
        }
    }

    /// The file's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the settings, repairing the file if it needs it. See the type's docs for every case.
    pub fn load(&self) -> LoadedSettings<T> {
        // Whole files can be read without exclusion. Once a repair is needed, reread under the
        // writer's lock: the source, aside and replacement must describe the same transaction.
        let mut lock = None;
        loop {
            let Damaged { text, error } = match read_whole(&self.path) {
                Ok(loaded) => {
                    if let SettingsOutcome::Unreadable(error) = &loaded.outcome {
                        tracing::error!(
                            target: LOG_TARGET,
                            file = %self.path.display(),
                            %error,
                            "couldn't read the settings; using the defaults"
                        );
                    }
                    return loaded;
                }
                Err(damaged) => damaged,
            };
            if lock.is_some() {
                return self.repair(&text, &error);
            }
            lock = Some(WriteLock::take(&self.lock_path));
        }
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

    /// Serializes `value` into plain bytes, for [`write`](Self::write) to put on disk later and
    /// elsewhere.
    pub fn snapshot(&self, value: &T) -> Result<Snapshot<Self>, DocumentError> {
        to_ron(value).map(|text| Snapshot::new(text.into_bytes()))
    }

    /// Replaces the file. Whatever goes wrong, the old file or the new one is there whole. It can
    /// stall for as long as the storage does: see the crate docs.
    pub fn write(&self, snapshot: &Snapshot<Self>) -> io::Result<()> {
        let _lock = WriteLock::take(&self.lock_path);
        (self.replace)(&self.path, &snapshot.bytes)
    }

    /// [`write`](Self::write), unless there's a file already, which stays: whether it wrote. Every copy of the
    /// game looks under the writer's lock, so of two that start together the second can't undo what the first
    /// has written since.
    pub fn create(&self, snapshot: &Snapshot<Self>) -> io::Result<bool> {
        let _lock = WriteLock::take(&self.lock_path);
        if fs::exists(&self.path)? {
            return Ok(false);
        }
        (self.replace)(&self.path, &snapshot.bytes).map(|()| true)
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
        let kept_aside = keep_aside(&self.path, error);
        // A failure here leaves the damaged file for the next launch to repair again: this launch
        // has its value either way.
        match self.snapshot(&value) {
            Ok(snapshot) => {
                if let Err(error) = (self.replace)(&self.path, &snapshot.bytes) {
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
