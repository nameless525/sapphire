//! The stat cache (M6 C11): each file's path, size and modification time, mapped to its bytes' hash, so a
//! cook knows an unchanged file's hash without reading it.
//!
//! A cook hashes every source to key it, every file a key reads besides (a glTF's buffers, a map's images, a
//! zone's prefabs), and every cooked output to see whether it holds what the store does. Through a
//! [`StatCache`] a file whose size and modification time, to the nanosecond, are those recorded beside its
//! path is a hit for [`StatCache::hash`], and its recorded hash stands without a read. **A file read is hashed
//! ([`StatCache::read`]),** the first time a cook reads it and whenever something kept is made of it
//! ([`crate::sources`] says when a second look may go by the stat): what is derived from bytes (a parse, an answer, a cook) is
//! kept under those bytes' own hash, never a stat's. So only a file the cook doesn't read is known by its
//! stat: a file a key needs only the hash of (a glTF's buffers, a map's images, a zone's prefabs), a cooked
//! output, a pack. A source planning reads (an image for its header, a glTF for its skeleton) is hashed.
//! Anything hashed is recorded when its stat held still while it was.
//!
//! - **The racy case:** a file can be rewritten within its modification time's resolution (a second on some
//!   file systems, two on FAT) and keep its size and time. So a file modified less than [`RACY_SECONDS`]
//!   before the cook began (the store's opening, from `sapphire_time`) is never recorded, from a read or a
//!   hash: it is hashed each time a cook looks it up, until it has been still that long when a cook begins.
//!   A file the cook itself wrote is recorded, as it wrote those bytes. And an entry whose time isn't before
//!   the second the stat file was written is dropped when the file is read. On the miss path the cook hashes
//!   the bytes it cooks besides, so a save it can't see is refused rather than stored under the old key.
//! - **What it can't see:** another file put in place with the same size and the same modification time:
//!   an archive's (a zip keeps two seconds), `rsync -a`'s or `cp -p`'s, or a backup's or a sync's restored
//!   times. Nanosecond times make that unlikely, coarse ones less so. Sources on a network mount carry the
//!   server's clock, while the cook's start is the local one, so skew between them moves the racy window.
//!   Such a file's key is the old one, so its old output is served; but nothing wrong is stored, since
//!   what's parsed or cooked is from bytes hashed as they were read, and a cook that reads bytes other than
//!   its key's fails, and records what it read, so the next knows it. Where nothing reads the file, delete
//!   [`STAT_FILE`] and the next cook hashes everything: that is the whole remedy.
//! - **It is local:** the stat file lives in the cache directory and never leaves its machine (a shared cache
//!   holds outputs by key, never this).
//! - **It keeps what it knows** of every file that still exists, seen this cook or not, so a store that
//!   serves several trees (both cooks' sources, the benchmark's) stays warm for each. That is bounded by the
//!   files on disk; deleting it clears it.
//! - **It is one file,** [`STAT_FILE`] in the cache's directory, versioned ([`FORMAT`]), written through a
//!   temporary file and a rename after a cook that learned something. One it can't read is an empty cache:
//!   every file is hashed, as without one. Deleting it is always safe.
//!
//! Without a cache directory the same counts are kept and nothing is recorded, so every file is hashed.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use sapphire_time::Stopwatch;
use serde::{Deserialize, Serialize};

/// The stat cache's file, in the content cache's directory. Never a key's fan-out directory, which is two hex
/// digits.
pub const STAT_FILE: &str = "stat-cache";
/// Marks a stat file.
const MAGIC: [u8; 4] = *b"SPST";
/// The stat file's layout: bump it whenever the encoding of its entries or what an entry means changes, and a
/// stat file of another reads as empty.
pub const FORMAT: u32 = 1;

/// How long before a cook began a file must have been modified for its hash to be recorded: two seconds,
/// for FAT's resolution and a coarse clock's edge.
pub const RACY_SECONDS: u64 = 2;

/// A file's size and modification time, as its metadata gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stat {
    size: u64,
    seconds: u64,
    nanos: u32,
}

impl Stat {
    /// `None` for a file system that keeps no modification time, or one before 1970: such a file is always
    /// hashed.
    fn of(metadata: &fs::Metadata) -> Option<Self> {
        let since = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
        Some(Self { size: metadata.len(), seconds: since.as_secs(), nanos: since.subsec_nanos() })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    stat: Stat,
    hash: [u8; blake3::OUT_LEN],
}

/// The stat file's payload after its magic and format: every entry, by path, in path order.
#[derive(Serialize, Deserialize)]
struct Written {
    entries: Vec<(String, Entry)>,
}

/// What a file is to a cook: what a key reads (a source, or a file a source names), or what a cook wrote (a
/// cooked output, a pack).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Source,
    Output,
}

/// How a cook came by its files' hashes, for one [`Role`]: what `cook --report` prints.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hashed {
    /// Lookups whose hash came from a file's stat: a file looked up again counts again.
    pub by_stat: u64,
    /// Files read and hashed.
    pub files: u64,
    /// What those held.
    pub bytes: u64,
    /// Time inside reading and hashing those hashed, on every thread: for people only, like every time in a
    /// report.
    pub time: Duration,
}

/// Each [`Role`]'s [`Hashed`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hashing {
    pub sources: Hashed,
    pub outputs: Hashed,
}

#[derive(Default)]
struct Counters {
    by_stat: AtomicU64,
    files: AtomicU64,
    bytes: AtomicU64,
    nanos: AtomicU64,
}

impl Counters {
    fn read(&self) -> Hashed {
        Hashed {
            by_stat: self.by_stat.load(Ordering::Relaxed),
            files: self.files.load(Ordering::Relaxed),
            bytes: self.bytes.load(Ordering::Relaxed),
            time: Duration::from_nanos(self.nanos.load(Ordering::Relaxed)),
        }
    }
}

/// The entries and their dirty flag move together, including while a save publishes them.
#[derive(Default)]
struct Seen {
    entries: HashMap<PathBuf, Entry>,
    changed: bool,
}

/// Files' hashes by their stat, as the content cache's [module docs](crate::cache) say. Shared by a cook's threads.
#[derive(Default)]
pub struct StatCache {
    /// Where it's kept, if anywhere.
    file: Option<PathBuf>,
    /// What the file held, less its racy entries.
    known: HashMap<PathBuf, Entry>,
    /// What this cook learned or confirmed.
    seen: Mutex<Seen>,
    /// When the cook began, in seconds since 1970: no file modified within [`RACY_SECONDS`] of it is recorded.
    began: u64,
    sources: Counters,
    outputs: Counters,
}

impl std::fmt::Debug for StatCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatCache").field("file", &self.file).field("known", &self.known.len()).finish()
    }
}

impl StatCache {
    /// The stat cache kept in `dir`, the content cache's directory, for a cook that began at `began`, in
    /// seconds since 1970: empty if its file is missing, damaged or of another [`FORMAT`].
    pub fn open(dir: &Path, began: u64) -> Self {
        let file = dir.join(STAT_FILE);
        let (known, dropped) = read_file(&file).unwrap_or_default();
        Self {
            file: Some(file),
            known,
            seen: Mutex::new(Seen { changed: dropped, ..Seen::default() }),
            began,
            ..Self::default()
        }
    }

    /// One kept nowhere: every file is hashed, and counted.
    pub fn none() -> Self {
        Self::default()
    }

    /// What this cook's files cost so far.
    pub fn hashing(&self) -> Hashing {
        Hashing { sources: self.sources.read(), outputs: self.outputs.read() }
    }

    /// The hash of the file at `path`, from its stat if that's recorded, or else read and hashed. `None` if
    /// there's no file.
    pub fn hash(&self, path: &Path, role: Role) -> io::Result<Option<blake3::Hash>> {
        let path = absolute(path)?;
        // A hit takes the file's metadata alone: opening it cost more than all the rest of a lookup, and a cook of
        // nothing new looks up some 17,000 files of the `budget` benchmark (M6 C11c).
        let known = match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => Stat::of(&metadata),
            Ok(_) => None,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        if let Some(hash) = self.lookup(&path, known) {
            self.counters(role).by_stat.fetch_add(1, Ordering::Relaxed);
            return Ok(Some(hash));
        }
        let mut file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let before = Stat::of(&file.metadata()?);
        let watch = Stopwatch::start();
        let mut hasher = blake3::Hasher::new();
        hasher.update_reader(&mut file)?;
        let hash = hasher.finalize();
        self.hashed(role, hasher.count(), &watch);
        self.learn(path, before, Stat::of(&file.metadata()?), hash, false);
        Ok(Some(hash))
    }

    /// The file at `path` and the hash of the bytes read, always hashed: whoever reads a file derives
    /// something from those bytes, which must be kept under their own hash. A recorded entry that disagrees (a
    /// replacement keeping size and time) is replaced.
    pub fn read(&self, path: &Path, role: Role) -> io::Result<(Vec<u8>, blake3::Hash)> {
        let path = absolute(path)?;
        let mut file = fs::File::open(&path)?;
        let before = Stat::of(&file.metadata()?);
        let mut bytes = Vec::with_capacity(before.map_or(0, |stat| stat.size as usize));
        file.read_to_end(&mut bytes)?;
        let after = Stat::of(&file.metadata()?);
        let hash = self.hash_bytes(&bytes, role);
        self.learn(path, before, after, hash, false);
        Ok((bytes, hash))
    }

    /// The hash of `bytes`, counted with the files'.
    pub fn hash_bytes(&self, bytes: &[u8], role: Role) -> blake3::Hash {
        let watch = Stopwatch::start();
        let hash = blake3::hash(bytes);
        self.hashed(role, bytes.len() as u64, &watch);
        hash
    }

    /// The file at `path`, and its hash as [`Self::hash`] knows it: by its stat if that's recorded. A replacement
    /// keeping size and time fools it as it fools a lookup, so nothing kept is made from the bytes until they're hashed.
    pub fn look(&self, path: &Path, role: Role) -> io::Result<(Vec<u8>, blake3::Hash)> {
        let path = absolute(path)?;
        let mut file = fs::File::open(&path)?;
        let before = Stat::of(&file.metadata()?);
        let mut bytes = Vec::with_capacity(before.map_or(0, |stat| stat.size as usize));
        file.read_to_end(&mut bytes)?;
        let after = Stat::of(&file.metadata()?);
        if before == after
            && let Some(hash) = self.lookup(&path, before)
        {
            self.counters(role).by_stat.fetch_add(1, Ordering::Relaxed);
            return Ok((bytes, hash));
        }
        let hash = self.hash_bytes(&bytes, role);
        self.learn(path, before, after, hash, false);
        Ok((bytes, hash))
    }

    /// Records that the file at `path` holds what hashes to `hash`, as a cook that has just written it knows.
    /// Nothing is recorded if there's no file there now.
    pub fn wrote(&self, path: &Path, hash: blake3::Hash) -> io::Result<()> {
        let path = absolute(path)?;
        let stat = match fs::metadata(&path) {
            Ok(metadata) => Stat::of(&metadata),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        self.learn(path, stat, stat, hash, true);
        Ok(())
    }

    /// Writes what this cook learned to the stat file, if it learned anything and there's a file to keep: every
    /// entry it saw, and those it didn't whose files are still there. Through a temporary file and a rename, so
    /// two cooks at once each leave a whole file, whichever is last.
    pub fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        let mut state = self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !state.changed {
            return Ok(());
        }
        let seen = &state.entries;
        let mut entries: Vec<(String, Entry)> = Vec::with_capacity(seen.len().max(self.known.len()));
        for (path, entry) in seen {
            if let Some(path) = path.to_str() {
                entries.push((path.to_owned(), *entry));
            }
        }
        for (path, entry) in &self.known {
            if !seen.contains_key(path)
                && path.is_file()
                && let Some(path) = path.to_str()
            {
                entries.push((path.to_owned(), *entry));
            }
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let mut bytes = Vec::with_capacity(8 + entries.len() * 80);
        bytes.extend_from_slice(&MAGIC);
        bytes.extend_from_slice(&FORMAT.to_le_bytes());
        let payload = sapphire_serialize::postcard::to_allocvec(&Written { entries })
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        bytes.extend_from_slice(&payload);
        let dir = file.parent().expect("in the cache's directory");
        fs::create_dir_all(dir)?;
        crate::meta::replace_file(file, &bytes)?;
        // What cooks killed at this left: a store no one prunes would keep them for good.
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            crate::meta::remove_abandoned(&entry);
        }
        state.changed = false;
        Ok(())
    }

    /// The recorded hash of the file at `path` with `stat`, if one stands.
    fn lookup(&self, path: &Path, stat: Option<Stat>) -> Option<blake3::Hash> {
        let stat = stat?;
        let mut seen = self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = seen.entries.get(path).copied();
        let entry = previous.or_else(|| self.known.get(path).copied()).filter(|entry| entry.stat == stat)?;
        if previous.is_none() {
            seen.entries.insert(path.to_owned(), entry);
        }
        Some(blake3::Hash::from_bytes(entry.hash))
    }

    /// Records `hash` for `path`, if its stat held still while it was read (one that moved says the file
    /// changed meanwhile) and, unless the cook `wrote` it, it was modified at least [`RACY_SECONDS`] before the
    /// cook began: a later save within its time's resolution could keep its stat.
    fn learn(
        &self,
        path: PathBuf,
        before: Option<Stat>,
        after: Option<Stat>,
        hash: blake3::Hash,
        wrote: bool,
    ) {
        let (Some(before), Some(after)) = (before, after) else { return };
        if self.file.is_none() || before != after {
            return;
        }
        if !wrote && after.seconds.saturating_add(RACY_SECONDS) > self.began {
            return;
        }
        let entry = Entry { stat: after, hash: *hash.as_bytes() };
        let mut seen = self.seen.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if seen.entries.get(&path).or_else(|| self.known.get(&path)) != Some(&entry) {
            seen.changed = true;
        }
        seen.entries.insert(path, entry);
    }

    fn hashed(&self, role: Role, bytes: u64, watch: &Stopwatch) {
        let counters = self.counters(role);
        counters.files.fetch_add(1, Ordering::Relaxed);
        counters.bytes.fetch_add(bytes, Ordering::Relaxed);
        let nanos = u64::try_from(watch.elapsed().as_nanos()).unwrap_or(u64::MAX);
        counters.nanos.fetch_add(nanos, Ordering::Relaxed);
    }

    fn counters(&self, role: Role) -> &Counters {
        match role {
            Role::Source => &self.sources,
            Role::Output => &self.outputs,
        }
    }
}

/// `path` made absolute against the working directory, so a relative path from another directory never
/// names another file's entry.
fn absolute(path: &Path) -> io::Result<PathBuf> {
    std::path::absolute(path)
}

/// The entries the stat file at `path` holds that may stand, and whether any were dropped as racy. `None` if
/// it can't be read.
fn read_file(path: &Path) -> Option<(HashMap<PathBuf, Entry>, bool)> {
    let mut file = fs::File::open(path).ok()?;
    let written = Stat::of(&file.metadata().ok()?)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let (magic, rest) = bytes.split_first_chunk::<4>()?;
    let (format, payload) = rest.split_first_chunk::<4>()?;
    if *magic != MAGIC || u32::from_le_bytes(*format) != FORMAT {
        return None;
    }
    let Written { entries } = sapphire_serialize::postcard::from_bytes(payload).ok()?;
    let count = entries.len();
    // Racy: modified in the second the stat file was written, or after.
    let known: HashMap<PathBuf, Entry> = entries
        .into_iter()
        .filter(|(_, entry)| entry.stat.seconds < written.seconds)
        .map(|(path, entry)| (PathBuf::from(path), entry))
        .collect();
    let dropped = known.len() != count;
    Some((known, dropped))
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;
    use crate::test_util::TempDir;

    /// When a cook began that began long after every file a test writes was saved, so none is racy by it.
    const LONG_AFTER: u64 = u64::MAX;

    /// Sets `path`'s modification time to `seconds` past 1970, and `nanos`.
    fn set_time(path: &Path, seconds: u64, nanos: u32) {
        let time = UNIX_EPOCH + Duration::new(seconds, nanos);
        fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }

    /// `hashed`'s counts, less its time, which no test can hold.
    fn counted(hashed: Hashed) -> Hashed {
        Hashed { time: Duration::ZERO, ..hashed }
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn a_failed_stat_save_can_be_retried_without_relearning_anything() {
        let dir = TempDir::new("stat_retry");
        let cache = dir.path().join("cache");
        let path = dir.path().join("source");
        fs::write(&path, b"source").unwrap();
        set_time(&path, 1_000_000, 10);
        let first = StatCache::open(&cache, LONG_AFTER);
        let hash = first.hash(&path, Role::Source).unwrap().unwrap();
        fs::write(&cache, b"busy").unwrap();
        assert!(first.save().is_err());
        fs::remove_file(&cache).unwrap();
        first.save().unwrap();
        let next = StatCache::open(&cache, LONG_AFTER);
        assert_eq!(next.hash(&path, Role::Source).unwrap(), Some(hash));
        assert_eq!(next.hashing().sources.files, 0);
    }

    #[test]
    fn a_save_removes_what_a_killed_one_left() {
        let dir = TempDir::new("stat_abandoned");
        let (cache, source) = (dir.path().join("cache"), dir.path().join("source"));
        fs::create_dir_all(&cache).unwrap();
        fs::write(&source, b"source").unwrap();
        let [dead, writing, other] =
            [".stat-cache.7-0.tmp", ".stat-cache.7-1.tmp", "notes.tmp"].map(|name| {
                fs::write(cache.join(name), b"half").unwrap();
                cache.join(name)
            });
        for old in [&dead, &other] {
            set_time(old, 1_000_000, 0);
        }
        let stats = StatCache::open(&cache, LONG_AFTER);
        stats.hash(&source, Role::Source).unwrap();
        stats.save().unwrap();
        assert!(!dead.exists(), "its cook is long gone");
        assert!(writing.exists() && other.exists(), "another cook may be at one, and the other is no cook's");
    }

    #[test]
    fn an_unchanged_file_is_known_by_its_stat_and_a_changed_one_is_hashed() {
        let dir = TempDir::new("stat_cache_hits");
        let (cache, source) = (dir.path().join("cache"), dir.path().join("source.bin"));
        fs::write(&source, b"first").unwrap();
        set_time(&source, 1_000_000, 100);
        let stats = StatCache::open(&cache, LONG_AFTER);
        assert_eq!(stats.hash(&source, Role::Source).unwrap(), Some(blake3::hash(b"first")));
        assert_eq!(counted(stats.hashing().sources), Hashed { files: 1, bytes: 5, ..Hashed::default() });
        stats.save().unwrap();

        let stats = StatCache::open(&cache, LONG_AFTER);
        assert_eq!(stats.hash(&source, Role::Source).unwrap(), Some(blake3::hash(b"first")));
        // What's read is hashed, whatever its stat says.
        let (bytes, hash) = stats.read(&source, Role::Source).unwrap();
        assert_eq!((bytes.as_slice(), hash), (&b"first"[..], blake3::hash(b"first")));
        assert_eq!(
            counted(stats.hashing().sources),
            Hashed { by_stat: 1, files: 1, bytes: 5, ..Hashed::default() }
        );
        assert_eq!(stats.hash(&dir.path().join("missing"), Role::Source).unwrap(), None);

        // Another size, or another time by 100 ns, is hashed again: NTFS keeps a file's time in steps of 100 ns,
        // so a nanosecond apart is the same time there.
        fs::write(&source, b"second!").unwrap();
        set_time(&source, 1_000_000, 100);
        assert_eq!(stats.hash(&source, Role::Output).unwrap(), Some(blake3::hash(b"second!")));
        fs::write(&source, b"third!!").unwrap();
        set_time(&source, 1_000_000, 200);
        assert_eq!(stats.hash(&source, Role::Output).unwrap(), Some(blake3::hash(b"third!!")));
        assert_eq!(counted(stats.hashing().outputs), Hashed { files: 2, bytes: 14, ..Hashed::default() });
        // And what it learned stands within the cook, and is kept.
        assert_eq!(stats.hash(&source, Role::Output).unwrap(), Some(blake3::hash(b"third!!")));
        assert_eq!(stats.hashing().outputs.by_stat, 1);
        stats.save().unwrap();
        let stats = StatCache::open(&cache, LONG_AFTER);
        assert_eq!(stats.hash(&source, Role::Source).unwrap(), Some(blake3::hash(b"third!!")));
        assert_eq!(counted(stats.hashing().sources), Hashed { by_stat: 1, ..Hashed::default() });
    }

    /// A file rewritten in the second its stat file was written, the same size and (on a file system that keeps
    /// only seconds) the same time, is hashed again; from the next write of the stat file it stands.
    #[test]
    fn a_file_rewritten_within_the_stat_files_second_is_hashed_again() {
        let dir = TempDir::new("stat_cache_racy");
        let (cache, source) = (dir.path().join("cache"), dir.path().join("source.bin"));
        fs::write(&source, b"before").unwrap();
        let stats = StatCache::open(&cache, LONG_AFTER);
        stats.hash(&source, Role::Source).unwrap();
        stats.save().unwrap();
        // The stat file's second, and the source's time in it: as a file system keeping seconds would.
        let written = modified(&cache.join(STAT_FILE)).duration_since(UNIX_EPOCH).unwrap().as_secs();
        set_time(&cache.join(STAT_FILE), written, 0);
        let rewritten = |bytes: &[u8]| {
            fs::write(&source, bytes).unwrap();
            set_time(&source, written, 0);
        };
        rewritten(b"before");
        let stats = StatCache::open(&cache, LONG_AFTER);
        stats.hash(&source, Role::Source).unwrap();
        stats.save().unwrap();
        set_time(&cache.join(STAT_FILE), written, 0);
        rewritten(b"after!");
        let stats = StatCache::open(&cache, LONG_AFTER);
        assert_eq!(stats.hash(&source, Role::Source).unwrap(), Some(blake3::hash(b"after!")), "racy: hashed");
        assert_eq!(stats.hashing().sources.files, 1);

        // Written a second later, the entry stands.
        stats.save().unwrap();
        set_time(&cache.join(STAT_FILE), written + 1, 0);
        let stats = StatCache::open(&cache, LONG_AFTER);
        assert_eq!(stats.hash(&source, Role::Source).unwrap(), Some(blake3::hash(b"after!")));
        assert_eq!(counted(stats.hashing().sources), Hashed { by_stat: 1, ..Hashed::default() });
    }

    #[test]
    fn a_damaged_or_foreign_stat_file_is_an_empty_cache_and_none_keeps_nothing() {
        let dir = TempDir::new("stat_cache_damaged");
        let (cache, source) = (dir.path().join("cache"), dir.path().join("source.bin"));
        fs::write(&source, b"bytes").unwrap();
        set_time(&source, 1_000_000, 0);
        let stats = StatCache::open(&cache, LONG_AFTER);
        stats.hash(&source, Role::Source).unwrap();
        stats.save().unwrap();
        let file = cache.join(STAT_FILE);
        let good = fs::read(&file).unwrap();
        for damaged in [&good[..good.len() - 1], &good[..6], b"SPST\x02\0\0\0", b""] {
            fs::write(&file, damaged).unwrap();
            let stats = StatCache::open(&cache, LONG_AFTER);
            stats.hash(&source, Role::Source).unwrap();
            assert_eq!(stats.hashing().sources.files, 1, "{damaged:?}");
        }
        let none = StatCache::none();
        none.hash(&source, Role::Source).unwrap();
        none.hash(&source, Role::Source).unwrap();
        none.save().unwrap();
        assert_eq!(none.hashing().sources.files, 2, "nothing recorded");

        // An entry a cook didn't see is kept while its file is there, and dropped once it's gone.
        let (other, third) = (dir.path().join("other.bin"), dir.path().join("third.bin"));
        for path in [&other, &third] {
            fs::write(path, b"other").unwrap();
            set_time(path, 1_000_000, 0);
        }
        fs::write(&file, &good).unwrap();
        let stats = StatCache::open(&cache, LONG_AFTER);
        stats.hash(&other, Role::Source).unwrap();
        stats.save().unwrap();
        fs::remove_file(&other).unwrap();
        let stats = StatCache::open(&cache, LONG_AFTER);
        stats.hash(&third, Role::Source).unwrap();
        stats.save().unwrap();
        let stats = StatCache::open(&cache, LONG_AFTER);
        let mut kept: Vec<_> = stats.known.keys().filter_map(|path| path.file_name()).collect();
        kept.sort();
        assert_eq!(kept, ["source.bin", "third.bin"]);
    }

    /// A file modified within [`RACY_SECONDS`] of the cook's start isn't recorded, by this cook or the stat file:
    /// a save after its hash, within its time's resolution, keeping its size and time, is hashed again, even
    /// though the stat file is written later (a fix after M6 C11's review).
    #[test]
    fn a_file_modified_just_before_the_cook_began_is_never_recorded() {
        let dir = TempDir::new("stat_cache_began");
        let path = dir.path().join("source.ron");
        let began = 2_000_000_000;
        let save = |bytes: &[u8], seconds| {
            fs::write(&path, bytes).unwrap();
            set_time(&path, seconds, 0);
        };
        save(b"before", began - 1);
        let stats = StatCache::open(dir.path(), began);
        assert_eq!(stats.hash(&path, Role::Source).unwrap(), Some(blake3::hash(b"before")));
        save(b"after!", began - 1);
        assert_eq!(stats.hash(&path, Role::Source).unwrap(), Some(blake3::hash(b"after!")), "the same cook");
        let (bytes, hash) = stats.read(&path, Role::Source).unwrap();
        assert_eq!((bytes.as_slice(), hash), (&b"after!"[..], blake3::hash(b"after!")));
        assert_eq!(counted(stats.hashing().sources), Hashed { files: 3, bytes: 18, ..Hashed::default() });
        // A settled file beside it is recorded, so the stat file is written, a minute after the cook began; the
        // racy file isn't in it, and the next cook hashes it.
        let settled = dir.path().join("settled.ron");
        fs::write(&settled, b"settled").unwrap();
        set_time(&settled, began - 60, 0);
        stats.hash(&settled, Role::Source).unwrap();
        stats.save().unwrap();
        set_time(&dir.path().join(STAT_FILE), began + 60, 0);
        let next = StatCache::open(dir.path(), began + 120);
        assert!(next.known.contains_key(&absolute(&settled).unwrap()), "the stat file was written");
        assert!(!next.known.contains_key(&absolute(&path).unwrap()), "without the racy file");
        save(b"later!", began - 1);
        assert_eq!(next.hash(&path, Role::Source).unwrap(), Some(blake3::hash(b"later!")), "the next cook");

        // Still for long enough before the cook began, it is recorded.
        save(b"settled", began - RACY_SECONDS);
        let stats = StatCache::open(dir.path(), began);
        stats.hash(&path, Role::Source).unwrap();
        stats.hash(&path, Role::Source).unwrap();
        assert_eq!(
            counted(stats.hashing().sources),
            Hashed { by_stat: 1, files: 1, bytes: 7, ..Hashed::default() }
        );
    }

    /// A file replaced by another of the same size and modification time, which its stat can't tell apart, is
    /// read with its own hash: what's derived from it is never kept under the other's (M6 C11's review).
    #[test]
    fn a_file_read_is_hashed_whatever_its_stat_says() {
        let dir = TempDir::new("stat_cache_read_hashes");
        let path = dir.path().join("document.ron");
        fs::write(&path, b"version one").unwrap();
        set_time(&path, 1_000_000, 7);
        let stats = StatCache::open(dir.path(), LONG_AFTER);
        assert_eq!(stats.hash(&path, Role::Source).unwrap(), Some(blake3::hash(b"version one")));
        fs::write(&path, b"version two").unwrap();
        set_time(&path, 1_000_000, 7);
        assert_eq!(
            stats.hash(&path, Role::Source).unwrap(),
            Some(blake3::hash(b"version one")),
            "blind by stat"
        );
        let (bytes, hash) = stats.read(&path, Role::Source).unwrap();
        assert_eq!((bytes.as_slice(), hash), (&b"version two"[..], blake3::hash(b"version two")));
        // And the entry is now the bytes read.
        assert_eq!(stats.hash(&path, Role::Source).unwrap(), Some(blake3::hash(b"version two")));
    }
}
