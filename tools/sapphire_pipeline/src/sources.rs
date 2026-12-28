//! What a cook reads of its content tree (M6 Z3): every file it reads or hashes is held to the first version of it
//! the cook met, from that read to the cook's last.
//!
//! A cooked product is kept for good under a key made of its inputs' hashes, and shared between machines. A cook
//! takes seconds to minutes, and an author saves files meanwhile, so a file may be one version where a plan or a key
//! reads it and another where a product is made from it. A product of the second under the first's key is never
//! repaired: the key stands for the old file, which comes back with an undo, another branch or another machine.
//!
//! So nothing under a cook opens a source with `fs::read`: it goes through [`Sources::read`], or [`Sources::hash`]
//! for a file only its key needs. The first answer is recorded by path, and a later one that differs is an error
//! naming the file ([`Changed`]). That holds whoever asks, whichever asset it's for and whether the two reads are in
//! the plan, a key, a cook or the audit after it, so a reader needn't know who else reads its file, nor have it in
//! its own key.
//!
//! - **What was there first is right.** A file saved before anything read it just cooks as it stands, and one saved
//!   with the same bytes changes nothing. A file that wasn't there when first asked for is held to that too.
//! - **A change is remembered,** whatever the reader makes of the error: [`Sources::changed`] names the file, and the
//!   cook asks before it keeps a product.
//! - **The next cook starts over,** with a record of its own, so it cooks what's there by then.
//! - **It costs a path and a hash a file.** A file only its key needs is known by its stat where the stat cache has it
//!   ([`StatCache`]). One whose bytes are read is hashed the first time, so a save that kept its size and time is seen;
//!   read again for a key or a check ([`Sources::look`]), its stat says it's the same; and what a product is made from
//!   is hashed whatever its stat says ([`Sources::read`], [`Sources::check`]).
//!
//! Sidecars aren't among them: a cook reads each once, before it plans, and works from what it read.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::ops::Deref;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use sapphire_serialize::AssetId;

use crate::cache::{Role, StatCache};
use crate::meta::SourceAsset;

/// What a cook first met at a path.
#[derive(Clone, Copy)]
struct Held {
    /// `None` for a file that wasn't there.
    hash: Option<blake3::Hash>,
    /// Whether the cook has hashed the file's bytes to it, rather than taken it from the stat cache.
    hashed: bool,
}

/// Each file a cook met, by its absolute path.
type First = HashMap<PathBuf, Held>;

/// A file of the content tree was saved during the cook: what [`Sources`]' reads fail with, inside an
/// [`io::Error`] so any reader's error carries it.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{} changed during the cook; cook again", path.display())]
pub struct Changed {
    pub path: PathBuf,
}

#[derive(Default)]
struct Record {
    stats: Arc<StatCache>,
    first: Mutex<First>,
    changed: OnceLock<PathBuf>,
}

/// A cook's reads of its sources: see the [module docs](self). A clone is the same record, so a cook's threads, its
/// zones' plans and what reads its sources after it all hold one. The default is for a reader on its own (a command,
/// a check, a test): it knows no stats, and holds files for as long as it lives.
#[derive(Clone, Default)]
pub struct Sources(Arc<Record>);

/// A source of the content tree, and the cook's reads of it and of what stands beside it.
#[derive(Clone, Copy, Debug)]
pub struct HeldSource<'a> {
    pub asset: &'a SourceAsset,
    pub files: &'a Sources,
}

impl<'a> HeldSource<'a> {
    /// Its file's bytes.
    ///
    /// # Errors
    ///
    /// As [`Sources::read`].
    pub fn bytes(self) -> io::Result<Vec<u8>> {
        self.files.bytes(&self.asset.path)
    }

    /// The source `id` of `sources`, read through `files`: what [`crate::merge::Lookup`]s answer.
    pub fn of(
        sources: &'a HashMap<AssetId, &'a SourceAsset>,
        files: &'a Sources,
    ) -> impl Fn(AssetId) -> Option<HeldSource<'a>> {
        move |id| sources.get(&id).map(|asset| HeldSource { asset, files })
    }
}

impl Deref for HeldSource<'_> {
    type Target = SourceAsset;

    fn deref(&self) -> &SourceAsset {
        self.asset
    }
}

impl fmt::Debug for Sources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let held = self.first().len();
        f.debug_struct("Sources").field("held", &held).field("changed", &self.0.changed.get()).finish()
    }
}

impl Sources {
    /// A new cook's, which knows files by `stats`.
    pub fn new(stats: &Arc<StatCache>) -> Self {
        Self(Arc::new(Record { stats: Arc::clone(stats), ..Record::default() }))
    }

    /// What files are known by their stat: a cook's outputs go to it, which nothing holds.
    pub fn stats(&self) -> &StatCache {
        &self.0.stats
    }

    /// The file at `path` and the hash of the bytes read, always hashed ([`StatCache::read`]).
    ///
    /// # Errors
    ///
    /// If it can't be read, or with [`Changed`] inside if it isn't what the cook first met.
    pub fn read(&self, path: &Path) -> io::Result<(Vec<u8>, blake3::Hash)> {
        self.held(path, self.stats().read(path, Role::Source))
    }

    /// The file at `path` and its hash, hashed the first time this cook reads it, and known by its stat after
    /// ([`StatCache::look`]): for a key, a check or an estimate. What a kept product is made from is always hashed, by
    /// [`Self::read`] or [`Self::check`].
    ///
    /// # Errors
    ///
    /// As [`Self::read`].
    pub fn look(&self, path: &Path) -> io::Result<(Vec<u8>, blake3::Hash)> {
        let held = held_path(path)?;
        let hashed = self.first().get(&held).is_some_and(|held| held.hashed);
        let stats = self.stats();
        let read = if hashed { stats.look(path, Role::Source) } else { stats.read(path, Role::Source) };
        self.held(path, read)
    }

    /// Hashes `bytes`, which [`Self::look`] took from the file at `path`, before something kept is made from them.
    ///
    /// # Errors
    ///
    /// With [`Changed`] inside if they aren't what the cook first met: a save keeping size and time, which a look
    /// can't see.
    pub fn check(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.hold(path, Some(self.stats().hash_bytes(bytes, Role::Source)), true)
    }

    /// `read`, what a read of `path` came to, if it's what the cook first met.
    fn held(
        &self,
        path: &Path,
        read: io::Result<(Vec<u8>, blake3::Hash)>,
    ) -> io::Result<(Vec<u8>, blake3::Hash)> {
        match &read {
            Ok((_, hash)) => self.hold(path, Some(*hash), true)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => self.hold(path, None, false)?,
            Err(_) => {}
        }
        read
    }

    /// [`Self::read`]'s bytes alone.
    ///
    /// # Errors
    ///
    /// As [`Self::read`].
    pub fn bytes(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.read(path).map(|(bytes, _)| bytes)
    }

    /// The hash of the file at `path`, from its stat where that's known ([`StatCache::hash`]); `None` if there's no
    /// file.
    ///
    /// # Errors
    ///
    /// As [`Self::read`].
    pub fn hash(&self, path: &Path) -> io::Result<Option<blake3::Hash>> {
        let hash = self.stats().hash(path, Role::Source)?;
        self.hold(path, hash, false)?;
        Ok(hash)
    }

    /// The file at `path` as text.
    ///
    /// # Errors
    ///
    /// As [`Self::read`], or if it isn't UTF-8.
    pub fn text(&self, path: &Path) -> io::Result<String> {
        String::from_utf8(self.bytes(path)?)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
    }

    /// The first file found changed, if any was: whatever was made of its error, nothing made since the first read of
    /// it may be kept.
    pub fn changed(&self) -> Option<&Path> {
        self.0.changed.get().map(PathBuf::as_path)
    }

    fn first(&self) -> MutexGuard<'_, First> {
        self.0.first.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Holds the file at `path`, found just now as `hash` (by its bytes if `hashed`), to what it was first.
    fn hold(&self, path: &Path, hash: Option<blake3::Hash>, hashed: bool) -> io::Result<()> {
        let path_held = held_path(path)?;
        let mut first = self.first();
        let held = first.entry(path_held).or_insert(Held { hash, hashed });
        if held.hash == hash {
            held.hashed |= hashed;
            return Ok(());
        }
        drop(first);
        if self.0.changed.set(path.to_owned()).is_ok() {
            // A file replaced by one of its size and time is known by now for what it is, which the next cook must
            // know too, or it would refuse the file as this one does. Not written, it's only that.
            let _ = self.stats().save();
        }
        Err(io::Error::other(Changed { path: path.to_owned() }))
    }
}

/// `path` absolute and without `.` and `..`, so two documents naming one file from two folders hold one entry. A `..`
/// after a link is kept, since it leads out of what the link leads to, and so is one after that.
///
/// Names differing in case alone are two entries, even where the file system holds one file for both, so a save between
/// a read by each isn't seen. A cook finds its sources by one scan, which gives each one name: only a document naming a
/// file in another case than its own gives it two.
fn held_path(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    if !path.components().any(|part| part == Component::ParentDir) {
        return Ok(path);
    }
    let mut held = PathBuf::with_capacity(path.as_os_str().len());
    for part in path.components() {
        match (part, held.components().next_back()) {
            (Component::ParentDir, Some(Component::Normal(_))) if !held.is_symlink() => {
                held.pop();
            }
            // The root's parent is the root.
            (Component::ParentDir, Some(Component::RootDir)) => {}
            _ => held.push(part),
        }
    }
    Ok(held)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::test_util::TempDir;

    fn changed(error: &io::Error) -> Option<&Path> {
        Some(&error.get_ref()?.downcast_ref::<Changed>()?.path)
    }

    #[test]
    fn a_file_is_held_to_what_it_was_first_however_its_read() {
        let dir = TempDir::new("sources-held");
        let (path, other) = (dir.path().join("a.ron"), dir.path().join("b.ron"));
        fs::write(&path, "first").unwrap();
        let sources = Sources::default();
        let hash = sources.hash(&path).unwrap().expect("there");
        assert_eq!(sources.read(&path).unwrap(), (b"first".to_vec(), hash));
        // Saved with the same bytes, it's the same file; and one nothing has read may move.
        fs::write(&path, "first").unwrap();
        assert_eq!(sources.bytes(&path).unwrap(), b"first");
        assert_eq!(sources.changed(), None);

        fs::write(&path, "second").unwrap();
        let round = dir.path().join("folder/../a.ron");
        fs::create_dir(dir.path().join("folder")).unwrap();
        for error in [sources.read(&round).unwrap_err(), sources.hash(&path).unwrap_err()] {
            assert!(changed(&error).is_some(), "{error:?}");
            assert!(error.to_string().contains("cook again"), "{error}");
        }
        assert_eq!(sources.changed(), Some(round.as_path()), "the first, by the name it was read by");
        fs::write(&other, "unread until now").unwrap();
        assert!(sources.read(&other).is_ok());
        assert_eq!(Sources::default().bytes(&path).unwrap(), b"second", "the next cook starts over");
    }

    #[test]
    fn a_missing_file_is_held_to_being_missing_and_a_read_one_to_being_there() {
        let dir = TempDir::new("sources-missing");
        let path = dir.path().join("a.ron");
        let sources = Sources::default();
        assert_eq!(sources.hash(&path).unwrap(), None);
        assert_eq!(sources.read(&path).unwrap_err().kind(), io::ErrorKind::NotFound);
        fs::write(&path, "made").unwrap();
        assert!(changed(&sources.hash(&path).unwrap_err()).is_some());

        let sources = Sources::default();
        sources.hash(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(changed(&sources.read(&path).unwrap_err()).is_some());
    }

    /// A `..` after a link leads out of what the link leads to, however many there are.
    #[cfg(unix)]
    #[test]
    fn parents_after_a_link_dont_name_a_file_beside_it() {
        let dir = TempDir::new("sources-link");
        let root = dir.path();
        fs::create_dir_all(root.join("real/deep")).unwrap();
        std::os::unix::fs::symlink("real/deep", root.join("link")).unwrap();
        fs::write(root.join("f"), "the root's").unwrap();
        fs::write(root.join("real/deep/f"), "the deep one's").unwrap();
        let sources = Sources::default();
        assert_eq!(sources.bytes(&root.join("link/../../f")).unwrap(), b"the root's");
        assert_eq!(sources.bytes(&root.join("link/f")).unwrap(), b"the deep one's");
        assert_eq!(held_path(Path::new("/../f")).unwrap(), Path::new("/f"));
    }

    #[test]
    fn what_reads_after_a_cook_is_held_to_it() {
        let dir = TempDir::new("sources-after");
        let path = dir.path().join("a.ron");
        fs::write(&path, "cooked").unwrap();
        let sources = Sources::default();
        sources.hash(&path).unwrap();
        // Its own record, as a report keeps it past its cook.
        let after = sources.clone();
        drop(sources);
        assert_eq!(after.bytes(&path).unwrap(), b"cooked");
        fs::write(&path, "saved").unwrap();
        assert!(changed(&after.read(&path).unwrap_err()).is_some());
    }

    /// A look hashes a file once a cook, by its bytes, and knows it by its stat after; a read always hashes it.
    #[test]
    fn a_look_hashes_a_file_once_a_cook() {
        let dir = TempDir::new("sources-look");
        let path = dir.path().join("a.ron");
        let save = |bytes: &str| {
            fs::write(&path, bytes).unwrap();
            let long_ago = std::time::UNIX_EPOCH + std::time::Duration::new(1_000_000, 9);
            fs::File::options().write(true).open(&path).unwrap().set_modified(long_ago).unwrap();
        };
        save("first");
        let stats = Arc::new(StatCache::open(dir.path(), u64::MAX));
        let sources = Sources::new(&stats);
        let hashed = || stats.hashing().sources.files;
        for _ in 0..3 {
            assert_eq!(sources.look(&path).unwrap().0, b"first");
            assert_eq!(hashed(), 1);
        }
        assert_eq!(sources.bytes(&path).unwrap(), b"first");
        assert_eq!(hashed(), 2);
        // Saved keeping its size and time: a look has hashed it already, so only what hashes again sees that.
        save("other");
        let (looked, _) = sources.look(&path).unwrap();
        assert!(changed(&sources.check(&path, &looked).unwrap_err()).is_some());
        assert!(changed(&sources.read(&path).unwrap_err()).is_some());

        // Between two cooks, the next one's first look hashes it, whatever the stat cache says, and puts that right.
        save("third");
        let sources = Sources::new(&stats);
        let stale = sources.hash(&path).unwrap();
        assert_ne!(stale, Some(blake3::hash(b"third")), "known by its stat");
        assert!(changed(&sources.look(&path).unwrap_err()).is_some());
        let next = Sources::new(&Arc::new(StatCache::open(dir.path(), u64::MAX)));
        assert_eq!(next.hash(&path).unwrap(), Some(blake3::hash(b"third")), "kept for the next cook");
        // Read in a plan, so before its key, it's the new one from the start.
        save("fifth");
        let sources = Sources::new(&stats);
        assert_eq!(sources.look(&path).unwrap().0, b"fifth");
        assert_eq!(sources.hash(&path).unwrap(), Some(blake3::hash(b"fifth")));
    }

    /// What reads a file past a cook's [`Sources`]: opening it, a record of one's own, or a function that makes
    /// either for who reads one file. It looks for names, so a way to read that isn't here goes by unseen.
    const PAST: &[&str] = &[
        "fs::read(",
        "fs::read_to_string(",
        "File::open(",
        "ImageReader::open(",
        "image::open(",
        "Sources::default",
        "Sources::new(",
        "gltf::import(",
        "fbx::import(",
        "cook_mesh(",
        "cook_mesh_as(",
        "cook_mesh_in(",
        "read_whole(",
        "face_sheet(",
    ];

    /// How often each of the crate's files has one of [`PAST`], and why none of these reads a source for a cook: a new
    /// one belongs here with its reason, or goes through the cook's record.
    const UNHELD: &[(&str, usize, &str)] = &[
        ("anim_graph.rs", 2, "upgrade-graph, a command's own, outside a cook"),
        ("audit.rs", 1, "the audit as it was written"),
        ("bench.rs", 2, "gen-bench, which writes sources"),
        ("cache.rs", 2, "the store's entries"),
        ("cache/stat.rs", 4, "what `Sources` reads through"),
        ("character_maps.rs", 2, "a face map's sheet, for a command"),
        ("check.rs", 1, "`check`, a command's own record"),
        ("code_names.rs", 1, "the app's code"),
        ("combat.rs", 1, "a generator's source"),
        ("content_check.rs", 2, "content-check's own look, before it cooks"),
        ("cook.rs", 12, "cooked files, the cook's own record, and one mesh measured for a command"),
        ("documents.rs", 3, "documents shipped as they are, under no key"),
        ("extract.rs", 5, "extract and new-character, including sidecar splices outside a cook"),
        ("figure.rs", 1, "a figure's spec, for its generator"),
        ("import/fbx.rs", 1, "`import`, for what reads one file"),
        ("icon.rs", 1, "the app's icon"),
        ("import/gltf.rs", 3, "the same, and the check's look at a document, which it then holds"),
        ("index.rs", 3, "the index as it was written, and cooked files"),
        ("lookdev.rs", 1, "a generator's source"),
        ("main.rs", 5, "the bakes' commands"),
        ("material.rs", 1, "cooked textures"),
        ("meta.rs", 2, "sidecars, and a new one's VRM version"),
        ("pack.rs", 3, "cooked files and packs"),
        ("preset.rs", 1, "presets, for a new sidecar"),
        ("probes.rs", 1, "cooked meshes"),
        ("refusal.rs", 1, "where in a document a cook that failed points"),
        ("release.rs", 8, "packs and what ships beside them"),
        ("release/fixed.rs", 2, "released packs and the fixed-body manifest"),
        ("release/patch_size.rs", 3, "packs"),
        ("scaffold.rs", 3, "new-character and the like, which write sources"),
        ("scaffold/bind.rs", 2, "the same"),
        ("sidecar_edit.rs", 2, "a sidecar and its mesh, for the editor"),
        ("test_util.rs", 1, "tests' cooked files"),
        ("tree.rs", 1, "a tree's spec, for its generator"),
        ("tree/cover.rs", 1, "the same"),
        ("ui.rs", 1, "cooked screens"),
        ("vo.rs", 4, "vo, which writes sources"),
        ("zone.rs", 2, "`read_whole`, for a zone on its own"),
    ];

    #[test]
    fn no_source_is_read_past_the_record() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        let mut folders = vec![src.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(&src).unwrap().to_string_lossy().replace('\\', "/");
                // Generators write sources, before any cook.
                if path.is_dir() {
                    if !["bench", "samples", "tests"].iter().any(|folder| name.ends_with(folder)) {
                        folders.push(path);
                    }
                    continue;
                }
                if !name.ends_with(".rs") || name.ends_with("tests.rs") {
                    continue;
                }
                let text = fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
                let opens = code
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .map(|line| PAST.iter().map(|past| line.matches(past).count()).sum::<usize>())
                    .sum::<usize>();
                if opens > 0 {
                    found.push((name, opens));
                }
            }
        }
        found.sort();
        let mut unheld: Vec<(String, usize)> =
            UNHELD.iter().map(|(name, opens, _)| ((*name).to_owned(), *opens)).collect();
        unheld.sort();
        assert_eq!(found, unheld);
    }
}
