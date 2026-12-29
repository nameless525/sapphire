//! The content cache: cooked outputs stored under a key over everything that determines them
//! (spec §5.27).
//!
//! # The key
//!
//! A [`CacheKey`] is blake3 over:
//!
//! - the source file's bytes;
//! - the [`Recipe`]: the importer's and cooker's names and versions, and the cooked format's
//!   own version;
//! - the import settings from the sidecar and, for an image, the decoder its extension selects;
//! - the target cook and, for block encoders, the host architecture;
//! - every [`Dependency`]: other files the importer reads (a glTF's external buffers), and
//!   other assets whose cooked output the cooker reads, each by its own key.
//!
//! It leaves out what can't change the output: the source's path (so a moved or renamed
//! source is a hit), its asset ID (so a copied source is a hit), and the pipeline binary (so
//! rebuilding the pipeline recooks nothing). That makes one rule binding: **a change to an
//! importer or cooker that changes its output for the same input must bump that
//! [`Stage`]'s version.** So must a new refusal in what the runtime reads, since a hit is never read again: the cook
//! would pass what the game then refuses. Only `cook --verify-hits`, on a sample, checks keys against the code
//! (below), and deleting the cache directory is the remedy for a forgotten bump. A cooked format's version is in the key, so
//! bumping one (`Mesh::VERSION`) recooks everything in that format without a stage bump.
//!
//! The packer (M1 A4) caches each asset's encoding for packs under [`CacheKey::packed`], over
//! the cooked bytes' hash, their kind, the packer's stage and the codec, and records each pack's hash under
//! [`CacheKey::pack`], over its assets' IDs and packed keys, in the same store.
//!
//! New kinds of asset plug in without changing the key: textures, materials and skinned
//! meshes each brought an [`ImportSettings`] variant and a [`Recipe`], and a material, which
//! reads its textures' cooked output, lists each as a [`Dependency::Asset`] (M1 A3). The key's inputs are
//! encoded with postcard, with named fields for sidecar data (see `sidecar_key`).
//!
//! # The store
//!
//! [`Cache`] is the local store: a directory (`target/content/cache` under xtask) with one
//! file per key. Each entry carries the blake3 hash of its output, so a damaged entry reads
//! as a miss and is cooked again, and an output can be checked against an entry without
//! reading the entry's payload. Writes go through a uniquely named temporary file and a
//! rename, so concurrent cooks (desktop and mobile, whose keys differ) share one directory.
//!
//! # Hygiene (M6 C11)
//!
//! - **The stat cache** ([`StatCache`], one file in the store's directory) knows an unchanged file's hash by
//!   its path, size and modification time, so a cook that changed nothing hashes no source and no output.
//! - **Last use:** an entry read by a cook has its modification time set to the cook's start, once a cook
//!   and only if it was last set more than [`TOUCH_AFTER`] before, so a cook of nothing new rarely writes
//!   to the store; an entry written has its writing's time.
//! - **Pruning** ([`Cache::prune`], `cook --cache-max`) removes the entries least recently used until the
//!   store fits a size, never one the cook read or wrote, so what it just used is there for the next.
//! - **Checking hits** (`cook --verify-hits`) recooks a seeded sample of a cook's hits from their sources
//!   and fails on one whose bytes differ, naming the stages whose version should have moved: the one rule
//!   above, caught on the local store.
//!
//! Every [`Cache`] of one directory in a process shares the stat cache and what was used, so a cook, its
//! audit, its index and its packs are one cook to them. Deleting the directory, or `cargo clean`, is always
//! safe.
//!
//! # Later milestones
//!
//! - A shared cache (CI and other machines) behind the same key, checked after the local one (M6 C10), and
//!   a nightly check of its hits against their sources.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, UNIX_EPOCH};

use sapphire_assets::pack::Codec;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_serialize::postcard;
use serde::Serialize;

use crate::cook::{Cook, Recipe};
use crate::meta::ImportSettings;

mod stat;

pub use stat::{FORMAT as STAT_FORMAT, Hashed, Hashing, RACY_SECONDS, Role, STAT_FILE, StatCache};

/// Separates cache keys from every other use of blake3. Changing the key's encoding changes
/// keys anyway, so this only changes if keys ever need to be told apart from an older scheme.
const KEY_CONTEXT: &str = "sapphire_pipeline 2026-10-24 content cache key v2";
/// Separates the packer's keys from cook keys and from each other.
const PACKED_CONTEXT: &str = "sapphire_pipeline 2026-10-25 packed asset key";
const PACK_CONTEXT: &str = "sapphire_pipeline 2026-10-25 pack key";
const REACH_CONTEXT: &str = "sapphire_pipeline 2026-11-03 pack reach key";
const PIPELINE_KEYS_CONTEXT: &str = "sapphire_pipeline 2026-11-03 pack pipeline keys key";
const PARSED_CONTEXT: &str = "sapphire_pipeline 2026-11-03 parsed document key";
const TILE_CONTEXT: &str = "sapphire_pipeline 2026-11-03 navigation tile key";
const AUDIT_CONTEXT: &str = "sapphire_pipeline 2026-11-17 cook audit key";
const INDEX_CONTEXT: &str = "sapphire_pipeline 2026-11-17 asset index key v2";
const CHECK_CONTEXT: &str = "sapphire_pipeline 2026-11-28 content check key";
const REPORT_CONTEXT: &str = "sapphire_pipeline 2026-12-28 cook report key";
const TABLE_CONTEXT: &str = "sapphire_pipeline 2026-12-20 table key";

/// Sidecars and their importers omit default fields. Postcard has no field names, so omitting
/// one of two adjacent fields of the same type would give both settings the same key. Use compact
/// RON for these values: it names the fields and the sidecar maps have stable order.
pub(crate) fn sidecar_key(value: &impl Serialize) -> String {
    sapphire_serialize::ron::ser::to_string(value).expect("sidecar settings always encode")
}

/// A move can change the decoder without changing the sidecar or the source bytes.
pub(crate) fn image_decoder(path: &Path, settings: &ImportSettings) -> Option<&'static str> {
    use crate::import::image::SourceFormat;

    if !matches!(settings, ImportSettings::Texture(_)) {
        return None;
    }
    Some(match SourceFormat::from_path(path) {
        Some(SourceFormat::Png) => "#image png",
        Some(SourceFormat::Tga) => "#image tga",
        Some(SourceFormat::Exr) => "#image exr",
        None => "#image unsupported",
    })
}

/// Merges and proxy palettes read raw sources. Bind each decoder to its own map's settings.
pub(crate) fn source_settings_key(source: &crate::meta::SourceAsset) -> String {
    let mut key = sidecar_key(&source.meta.importer);
    if let Some(decoder) = image_decoder(&source.path, &source.meta.importer) {
        key.push_str(decoder);
    }
    key
}

/// A pipeline stage as cache keys know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Stage {
    pub name: &'static str,
    /// Bump whenever the stage's output changes for the same input, so outputs cached by
    /// the old code aren't reused.
    pub version: u32,
}

/// Another input a cook reads besides its source file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dependency {
    /// A file the importer reads, by the path the source names it with (relative to the
    /// source's directory), and the blake3 hash of its bytes.
    File { path: String, hash: blake3::Hash },
    /// Another asset whose cooked output the cooker reads, by its ID and cache key.
    Asset { id: AssetId, key: CacheKey },
}

/// Everything that determines one cooked output.
#[derive(Clone, Copy, Debug)]
pub struct KeyInputs<'a> {
    /// blake3 of the source file's bytes.
    pub source: blake3::Hash,
    pub recipe: &'a Recipe,
    pub settings: &'a ImportSettings,
    pub cook: Cook,
    /// In any order.
    pub dependencies: &'a [Dependency],
}

/// The key a cooked output is cached under: see the [module docs](self).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CacheKey([u8; blake3::OUT_LEN]);

impl CacheKey {
    pub fn new(inputs: &KeyInputs<'_>) -> Self {
        Self::for_host(inputs, std::env::consts::ARCH)
    }

    fn for_host(inputs: &KeyInputs<'_>, architecture: &str) -> Self {
        /// The key's inputs as postcard encodes them: every field is length-prefixed or
        /// fixed-size, so no two sets of inputs encode the same.
        #[derive(Serialize)]
        struct Encoded<'a> {
            source: [u8; blake3::OUT_LEN],
            importer: (&'a str, u32),
            cooker: (&'a str, u32),
            format: u32,
            settings: String,
            cook: &'a str,
            dependencies: Vec<EncodedDependency<'a>>,
        }

        #[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
        enum EncodedDependency<'a> {
            File(&'a str, [u8; blake3::OUT_LEN]),
            Asset(AssetId, [u8; blake3::OUT_LEN]),
        }

        let KeyInputs { source, recipe, settings, cook, dependencies } = *inputs;
        let mut dependencies: Vec<_> = dependencies
            .iter()
            .map(|dependency| match dependency {
                Dependency::File { path, hash } => EncodedDependency::File(path, *hash.as_bytes()),
                Dependency::Asset { id, key } => EncodedDependency::Asset(*id, key.0),
            })
            .collect();
        // The cook reads its dependencies as a set.
        dependencies.sort();
        dependencies.dedup();
        let encoded = Encoded {
            source: *source.as_bytes(),
            importer: (recipe.importer.name, recipe.importer.version),
            cooker: (recipe.cooker.name, recipe.cooker.version),
            format: recipe.format,
            settings: sidecar_key(settings),
            cook: cook.name(),
            dependencies,
        };
        // The pinned texture kernels differ by host architecture. All tails, levels and
        // generated maps use this cooker, and sheets call its encoder directly. Readers of
        // those bytes (including terrain layers) include these keys as dependencies.
        if matches!(recipe.cooker, crate::texture::COOKER | crate::effect_sheet::COOKER) {
            Self::derive(KEY_CONTEXT, &(encoded, architecture))
        } else {
            Self::derive(KEY_CONTEXT, &encoded)
        }
    }

    /// The key a cooked asset's encoding for packs is cached under (M1 A4, see [`crate::pack`]):
    /// the blake3 hash of the cooked bytes it encodes, its kind as the number a pack's table stores, the
    /// packer's stage, and the codec and zstd level. Keyed by the bytes rather than the cook's key, so an
    /// encoding can never outlive the bytes it was made from; the asset's ID is left out, so identical cooks
    /// share one. The encoding holds the kind and the dependencies its kind reads from the bytes, so a kind
    /// renumbered at landing (`AssetKind::index` has no gaps) encodes again rather than packing its old number.
    pub fn packed(
        cooked: &blake3::Hash,
        kind: AssetKind,
        packer: Stage,
        codec: Codec,
        zstd_level: i32,
    ) -> Self {
        let kind = kind as u8;
        Self::derive(
            PACKED_CONTEXT,
            &(cooked.as_bytes(), kind, (packer.name, packer.version), codec, zstd_level),
        )
    }

    /// The key the report a cook writes beside its output is kept under, by that output's own key: a body
    /// profile's ([`crate::physique::report`]).
    pub fn report(cooked: &CacheKey) -> Self {
        Self::derive(REPORT_CONTEXT, &cooked.0)
    }

    /// The key what a cooked asset reaches is cached under ([`crate::pack`]): its bytes' hash and the
    /// stage that reads them.
    pub fn reach(cooked: &blake3::Hash, reader: Stage) -> Self {
        Self::derive(REACH_CONTEXT, &(cooked.as_bytes(), (reader.name, reader.version)))
    }

    /// The key a mesh's pipeline keys are cached under ([`crate::pack`]): its bytes' hash, those of the
    /// assets it references, whose flags they say, and the stage that reads them.
    pub fn pipeline_keys(cooked: &blake3::Hash, references: &[[u8; blake3::OUT_LEN]], reader: Stage) -> Self {
        Self::derive(PIPELINE_KEYS_CONTEXT, &(cooked.as_bytes(), references, (reader.name, reader.version)))
    }

    /// The key a table of what a whole cook reads is kept under (M6 C11c): which table, the stage that reads or
    /// writes each row, and every row's inputs, in order. The packer's (`reach`, `pipeline keys`, [`crate::pack`])
    /// hold each row's inputs as [`Self::reach`] or [`Self::pipeline_keys`] would key it alone; the outputs'
    /// record ([`OutputRecord`]) its cook and folder. One entry stands for a cook's thousands, so a cook of nothing
    /// new opens one file rather than one an asset.
    pub fn table(table: &str, reader: Stage, rows: &impl Serialize) -> Self {
        Self::derive(TABLE_CONTEXT, &(table, (reader.name, reader.version), rows))
    }

    /// The key a document's parse is recorded under: its bytes' hash and the stage that reads it.
    pub fn parsed(source: &blake3::Hash, reader: Stage) -> Self {
        Self::derive(PARSED_CONTEXT, &(source.as_bytes(), (reader.name, reader.version)))
    }

    /// The key a navigation tile's bake is recorded under: a hash of everything that makes it, and the
    /// stage that bakes it.
    pub fn tile(inputs: &blake3::Hash, baker: Stage) -> Self {
        Self::derive(TILE_CONTEXT, &(inputs.as_bytes(), (baker.name, baker.version)))
    }

    /// The key a part of the cook audit is kept under ([`crate::audit`]): the auditor's stage, which part
    /// (`whole`, `mesh`, `material`), and what it reads, the cook keys of the assets it audits among them.
    pub fn audit(auditor: Stage, part: &str, inputs: &impl Serialize) -> Self {
        Self::derive(AUDIT_CONTEXT, &((auditor.name, auditor.version), part, inputs))
    }

    /// The key a cook's asset index is kept under ([`crate::index`]): the stages whose output it holds (its
    /// own, the audit's and the check's) and what it reads, every asset's cook key and cooked bytes and every
    /// sidecar among them.
    pub fn index(stages: &[Stage], inputs: &impl Serialize) -> Self {
        let stages: Vec<(&str, u32)> = stages.iter().map(|stage| (stage.name, stage.version)).collect();
        Self::derive(INDEX_CONTEXT, &(stages, inputs))
    }

    /// The key what the content check measures of one source is kept under ([`crate::check`]): the
    /// checker's stage, which measurement (`mesh`, `springs`, `map`), and what it reads, the source's cook
    /// key among them.
    pub fn check(checker: Stage, part: &str, inputs: &impl Serialize) -> Self {
        Self::derive(CHECK_CONTEXT, &((checker.name, checker.version), part, inputs))
    }

    /// The key a pack's hash is recorded under: the packer's stage, the pack's name, and its
    /// assets by ID and [`Self::packed`] key, in ID order, their pipeline keys' rows, in the same
    /// order (a material in another pack can change them with no asset here changing), and the names those
    /// with one carry. Equal keys mean equal pack bytes.
    pub fn pack(
        packer: Stage,
        name: &str,
        assets: &[(AssetId, CacheKey)],
        pipeline_keys: &[u8],
        names: &[(AssetId, &str)],
    ) -> Self {
        let assets: Vec<(AssetId, [u8; blake3::OUT_LEN])> =
            assets.iter().map(|(id, key)| (*id, key.0)).collect();
        Self::derive(PACK_CONTEXT, &((packer.name, packer.version), name, assets, pipeline_keys, names))
    }

    /// The key an entry's path spells: its fan-out directory's two hex digits and its file's 62.
    fn from_hex(prefix: &str, rest: &str) -> Option<Self> {
        if prefix.len() != 2 || rest.len() != 2 * blake3::OUT_LEN - 2 || !is_hex(prefix) || !is_hex(rest) {
            return None;
        }
        blake3::Hash::from_hex(format!("{prefix}{rest}")).ok().map(|hash| Self(*hash.as_bytes()))
    }

    /// blake3 in derive-key mode over `inputs` as postcard encodes them.
    fn derive(context: &str, inputs: &impl Serialize) -> Self {
        let bytes = postcard::to_allocvec(inputs).expect("key inputs always encode");
        Self(*blake3::Hasher::new_derive_key(context).update(&bytes).finalize().as_bytes())
    }
}

/// A key's bytes, as another key's inputs hold it.
impl Serialize for CacheKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl fmt::Display for CacheKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&blake3::Hash::from_bytes(self.0).to_hex())
    }
}

impl fmt::Debug for CacheKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CacheKey({self})")
    }
}

/// A cache directory that can't be read or written.
#[derive(Debug, thiserror::Error)]
#[error("content cache: failed to access {}", path.display())]
pub struct CacheError {
    pub path: PathBuf,
    #[source]
    pub source: io::Error,
}

/// Marks a cache entry.
const ENTRY_MAGIC: [u8; 4] = *b"SPCE";
/// The entry layout this build reads and writes.
const ENTRY_FORMAT: u32 = 1;
/// Magic, format, payload length (u64) and the payload's blake3 hash, little-endian.
const ENTRY_HEADER_LEN: usize = 4 + 4 + 8 + blake3::OUT_LEN;

/// The local content cache: cooked outputs stored by [`CacheKey`] under a directory, at
/// `<root>/<first two hex digits>/<the other 62>`, and its [`StatCache`].
#[derive(Clone, Debug)]
pub struct Cache {
    root: PathBuf,
    store: Arc<Store>,
}

/// What every [`Cache`] of one directory in a process shares: one cook's view of it.
#[derive(Debug)]
struct Store {
    stats: Arc<StatCache>,
    /// Every key this cook read or wrote: [`Cache::prune`] never removes one.
    used: Mutex<HashSet<CacheKey>>,
    /// When the store was opened, in seconds since 1970: what a hit's entry is touched to.
    opened: u64,
}

/// The stores open in this process, by their directory made canonical.
static STORES: Mutex<Option<HashMap<PathBuf, Weak<Store>>>> = Mutex::new(None);

/// How long before a cook began an entry's last use must have been set for a hit to set it again: a cook of
/// nothing new within the hour writes nothing to the store, and least recently used is still right to the
/// hour.
pub const TOUCH_AFTER: Duration = Duration::from_secs(60 * 60);

/// What [`Cache::prune`] did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Entries removed.
    pub entries: u64,
    /// What they held.
    pub bytes: u64,
    /// What the store holds after, its stat file included.
    pub kept: u64,
    /// What the cook read or wrote, which pruning keeps whatever the size.
    pub used: u64,
}

impl Cache {
    /// The store at `root`, sharing its stat cache and what was used with every other `Cache` of it alive in
    /// this process. Hold one across a run that cooks, audits, indexes and packs, as `cook` does: each
    /// `Cache::new` while none lives starts a new record and reads the stat file again, and pruning keeps only
    /// what the record holds.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        // Made first, so every spelling of it, `..`s and links included, is one record from the start: a
        // store a cook can't make is an error at its first write.
        let _ = fs::create_dir_all(&root);
        let absolute =
            fs::canonicalize(&root).or_else(|_| std::path::absolute(&root)).unwrap_or_else(|_| root.clone());
        let mut stores = STORES.lock().unwrap_or_else(PoisonError::into_inner);
        let stores = stores.get_or_insert_with(HashMap::new);
        stores.retain(|_, store| store.strong_count() > 0);
        let store = stores.get(&absolute).and_then(Weak::upgrade).unwrap_or_else(|| {
            let opened = sapphire_time::calendar_seconds();
            let store = Arc::new(Store {
                stats: Arc::new(StatCache::open(&root, opened)),
                used: Mutex::new(HashSet::new()),
                opened,
            });
            stores.insert(absolute, Arc::downgrade(&store));
            store
        });
        Self { root, store }
    }

    /// Its stat cache.
    pub fn stats(&self) -> &Arc<StatCache> {
        &self.store.stats
    }

    /// Writes what its stat cache learned, if anything: after a cook, and again after whatever read more files
    /// through it (the packer).
    pub fn save_stats(&self) -> Result<(), CacheError> {
        self.store.stats.save().map_err(|source| CacheError { path: self.root.join(STAT_FILE), source })
    }

    /// Where the entry for `key` lives.
    pub fn entry_path(&self, key: &CacheKey) -> PathBuf {
        let hex = key.to_string();
        self.root.join(&hex[..2]).join(&hex[2..])
    }

    /// The blake3 hash of the output cached under `key`, from the entry's header, without
    /// reading the output itself. `None` if there is no usable entry.
    pub fn output_hash(&self, key: &CacheKey) -> Result<Option<blake3::Hash>, CacheError> {
        let path = self.entry_path(key);
        let mut header = [0; ENTRY_HEADER_LEN];
        let read = fs::File::open(&path).and_then(|mut file| {
            file.read_exact(&mut header)?;
            Ok(file)
        });
        match read {
            Ok(file) => {
                let hash = parse_header(&header).map(|(_, hash)| hash);
                if hash.is_some() {
                    self.used(key, &path, &file);
                }
                Ok(hash)
            }
            Err(error) if is_absent(&error) => Ok(None),
            Err(source) => Err(CacheError { path, source }),
        }
    }

    /// [`Self::output_hash`], from `record` where it holds `key` and the entry is there (M6 C11c): one look at the
    /// entry's metadata, which also says when it was last used, where reading its header opened it. The record was
    /// written from the entry's own header or bytes, and the bytes under a key are what its inputs cook to, so what
    /// it holds is what the header says. An entry too short for a header is asked as before.
    pub fn recorded_output_hash(
        &self,
        key: &CacheKey,
        record: &OutputRecord,
    ) -> Result<Option<blake3::Hash>, CacheError> {
        let Some(&hash) = record.hashes.get(key) else { return self.output_hash(key) };
        let path = self.entry_path(key);
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(source) => return Err(CacheError { path, source }),
        };
        if !metadata.is_file() || metadata.len() < ENTRY_HEADER_LEN as u64 {
            return self.output_hash(key);
        }
        self.used_as(key, &path, || Ok(metadata));
        Ok(Some(hash))
    }

    /// The record of what each output of the `cook` cook into the folder `out` was cached as, from its last cook
    /// that recorded one: empty if there's none, or it doesn't read.
    pub fn output_record(&self, out: &Path, cook: &str) -> Result<OutputRecord, CacheError> {
        let out = std::path::absolute(out).map_err(|source| CacheError { path: out.to_owned(), source })?;
        let key = CacheKey::table("outputs", OUTPUT_RECORD, &(ENTRY_FORMAT, cook, out.to_string_lossy()));
        let rows: Vec<([u8; blake3::OUT_LEN], [u8; blake3::OUT_LEN])> =
            self.get(&key)?.and_then(|bytes| postcard::from_bytes(&bytes).ok()).unwrap_or_default();
        let hashes =
            rows.into_iter().map(|(key, hash)| (CacheKey(key), blake3::Hash::from_bytes(hash))).collect();
        Ok(OutputRecord { key: Some(key), hashes })
    }

    /// Records each of `outputs`, a key and the hash of what's cached under it, as the record `last` was read
    /// from: written only if it differs.
    pub fn record_outputs(
        &self,
        last: &OutputRecord,
        outputs: impl Iterator<Item = (CacheKey, blake3::Hash)>,
    ) -> Result<(), CacheError> {
        let Some(key) = last.key else { return Ok(()) };
        let hashes: HashMap<CacheKey, blake3::Hash> = outputs.collect();
        if hashes == last.hashes {
            return Ok(());
        }
        let mut rows: Vec<([u8; blake3::OUT_LEN], [u8; blake3::OUT_LEN])> =
            hashes.iter().map(|(key, hash)| (key.0, *hash.as_bytes())).collect();
        rows.sort_unstable();
        self.put(&key, &postcard::to_allocvec(&rows).expect("hashes always encode"))
    }

    /// The output cached under `key`, or `None` if there is none or its entry is damaged
    /// (the next [`put`](Self::put) replaces it).
    pub fn get(&self, key: &CacheKey) -> Result<Option<Vec<u8>>, CacheError> {
        let path = self.entry_path(key);
        let mut file = match fs::File::open(&path) {
            Ok(file) => file,
            Err(error) if is_absent(&error) => return Ok(None),
            Err(source) => return Err(CacheError { path, source }),
        };
        let mut read = || -> io::Result<Option<Vec<u8>>> {
            let mut header = [0; ENTRY_HEADER_LEN];
            file.read_exact(&mut header)?;
            let Some((len, hash)) = parse_header(&header) else { return Ok(None) };
            // Validate against the file before allocating from an untrusted length.
            if len.checked_add(ENTRY_HEADER_LEN as u64) != Some(file.metadata()?.len()) {
                return Ok(None);
            }
            let Ok(len) = usize::try_from(len) else { return Ok(None) };
            let mut payload = vec![0; len];
            file.read_exact(&mut payload)?;
            let mut trailing = [0];
            if file.read(&mut trailing)? != 0 || blake3::hash(&payload) != hash {
                return Ok(None);
            }
            Ok(Some(payload))
        };
        match read() {
            Ok(output) => {
                if output.is_some() {
                    self.used(key, &path, &file);
                }
                Ok(output)
            }
            Err(error) if is_absent(&error) => Ok(None),
            Err(source) => Err(CacheError { path, source }),
        }
    }

    /// Stores `output` under `key`, replacing any entry there.
    pub fn put(&self, key: &CacheKey, output: &[u8]) -> Result<(), CacheError> {
        let path = self.entry_path(key);
        let error = |source| CacheError { path: path.clone(), source };
        let mut header = [0; ENTRY_HEADER_LEN];
        header[..4].copy_from_slice(&ENTRY_MAGIC);
        header[4..8].copy_from_slice(&ENTRY_FORMAT.to_le_bytes());
        header[8..16].copy_from_slice(&(output.len() as u64).to_le_bytes());
        header[16..].copy_from_slice(blake3::hash(output).as_bytes());
        let dir = path.parent().expect("entries live in a fan-out directory");
        fs::create_dir_all(dir).map_err(error)?;
        self.store.used.lock().unwrap_or_else(PoisonError::into_inner).insert(*key);
        crate::meta::replace_file_with(&path, |file| {
            file.write_all(&header)?;
            file.write_all(output)
        })
        .map_err(error)
    }

    /// Records that this cook used the entry for `key`, open as `file` at `path`, and the first time it does,
    /// sets the entry's last use if that was set more than [`TOUCH_AFTER`] before the cook began. Last use is
    /// a hint for pruning, so a store that won't take it is left as it is.
    fn used(&self, key: &CacheKey, path: &Path, file: &fs::File) {
        self.used_as(key, path, || file.metadata());
    }

    /// [`Self::used`], the entry's metadata from `metadata`, asked for only the first time.
    fn used_as(&self, key: &CacheKey, path: &Path, metadata: impl FnOnce() -> io::Result<fs::Metadata>) {
        if !self.store.used.lock().unwrap_or_else(PoisonError::into_inner).insert(*key) {
            return;
        }
        let opened = UNIX_EPOCH + Duration::from_secs(self.store.opened);
        let last = metadata().and_then(|metadata| metadata.modified());
        if last.is_ok_and(|last| last + TOUCH_AFTER < opened) {
            let _ = fs::File::options().write(true).open(path).and_then(|file| file.set_modified(opened));
        }
    }

    /// Removes the entries least recently used, by their modification times, until the store holds at most
    /// `max` bytes, its stat file included, but never one this cook read or wrote: a store whose cook used more
    /// than `max` keeps what it used. Files that aren't entries (another cook's temporary files) are
    /// not counted, and left alone but for those a killed cook left over a day ago.
    pub fn prune(&self, max: u64) -> Result<Pruned, CacheError> {
        let error = |path: &Path| {
            let path = path.to_owned();
            move |source| CacheError { path, source }
        };
        // Count a removal just once across cooks. On some filesystems two concurrent
        // unlinks of the same path can both report success. Lock before collecting sizes.
        let path = self.root.join("prune.lock");
        let lock = match fs::File::options().create(true).truncate(false).write(true).open(&path) {
            Ok(lock) => lock,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(Pruned::default()),
            Err(source) => return Err(CacheError { path, source }),
        };
        lock.lock().map_err(error(&path))?;
        let used = self.store.used.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let mut pruned = Pruned::default();
        pruned.kept += fs::metadata(self.root.join(STAT_FILE)).map_or(0, |metadata| metadata.len());
        let dirs = match fs::read_dir(&self.root) {
            Ok(dirs) => dirs,
            Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(pruned),
            Err(source) => return Err(CacheError { path: self.root.clone(), source }),
        };
        let mut candidates = Vec::new();
        for dir in dirs {
            let dir = dir.map_err(error(&self.root))?;
            let prefix = dir.file_name();
            let Some(prefix) = prefix.to_str().filter(|name| name.len() == 2 && is_hex(name)) else {
                continue;
            };
            if !dir.file_type().map_err(error(&dir.path()))?.is_dir() {
                continue;
            }
            for entry in fs::read_dir(dir.path()).map_err(error(&dir.path()))? {
                let entry = entry.map_err(error(&dir.path()))?;
                let name = entry.file_name();
                let Some(key) = name.to_str().and_then(|rest| CacheKey::from_hex(prefix, rest)) else {
                    crate::meta::remove_abandoned(&entry);
                    continue;
                };
                let metadata = match entry.metadata() {
                    Ok(metadata) => metadata,
                    // Removed meanwhile, for example by a clean.
                    Err(source) if source.kind() == io::ErrorKind::NotFound => continue,
                    Err(source) => return Err(error(&entry.path())(source)),
                };
                pruned.kept += metadata.len();
                if used.contains(&key) {
                    pruned.used += metadata.len();
                } else {
                    let last = metadata.modified().unwrap_or(UNIX_EPOCH);
                    candidates.push((last, entry.path(), metadata.len()));
                }
            }
        }
        candidates.sort();
        for (_, path, len) in candidates {
            if pruned.kept <= max {
                break;
            }
            match fs::remove_file(&path) {
                Ok(()) => {
                    pruned.entries += 1;
                    pruned.bytes += len;
                }
                Err(source) if source.kind() == io::ErrorKind::NotFound => {}
                Err(source) => return Err(error(&path)(source)),
            }
            pruned.kept -= len;
        }
        Ok(pruned)
    }
}

/// A size in bytes as `cook --cache-max` takes it: a whole number of bytes, or with `K`, `M`, `G` or `T` after
/// it (binary: `10G` is 10 GiB; `KiB`, `MiB`, `GiB`, `TiB` and a trailing `B` read the same).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size(pub u64);

/// A size [`Size`] can't read.
#[derive(Debug, thiserror::Error)]
#[error("not a size: give bytes, or a whole number with K, M, G or T after it (10G)")]
pub struct SizeError;

impl std::str::FromStr for Size {
    type Err = SizeError;

    fn from_str(text: &str) -> Result<Self, SizeError> {
        let upper = text.trim().to_ascii_uppercase();
        let text = upper.strip_suffix("IB").or_else(|| upper.strip_suffix('B')).unwrap_or(&upper);
        let digits = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        let shift = match &text[digits.len()..] {
            "" => 0,
            "K" => 10,
            "M" => 20,
            "G" => 30,
            "T" => 40,
            _ => return Err(SizeError),
        };
        let count: u64 = digits.trim().parse().map_err(|_| SizeError)?;
        count.checked_mul(1 << shift).map(Size).ok_or(SizeError)
    }
}

/// Whether `text` is lowercase hex digits only, as an entry's path spells a key.
fn is_hex(text: &str) -> bool {
    text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// An entry header's payload length and hash, or `None` if it isn't one this build wrote.
fn parse_header(header: &[u8; ENTRY_HEADER_LEN]) -> Option<(u64, blake3::Hash)> {
    let (magic, rest) = header.split_first_chunk::<4>()?;
    let (format, rest) = rest.split_first_chunk::<4>()?;
    let (len, hash) = rest.split_first_chunk::<8>()?;
    let hash: [u8; blake3::OUT_LEN] = hash.try_into().ok()?;
    (*magic == ENTRY_MAGIC && u32::from_le_bytes(*format) == ENTRY_FORMAT)
        .then(|| (u64::from_le_bytes(*len), blake3::Hash::from_bytes(hash)))
}

/// What each output of one cook into one folder was cached as, by its key, as its last cook recorded it
/// ([`Cache::output_record`], M6 C11c): what a cook of nothing new asks rather than each entry's header, the
/// `budget` benchmark's 5,972 of them.
#[derive(Debug, Default)]
pub struct OutputRecord {
    /// Where it's kept, if it is.
    key: Option<CacheKey>,
    hashes: HashMap<CacheKey, blake3::Hash>,
}

/// The stage that writes the outputs' record: bump it when what the record means changes.
const OUTPUT_RECORD: Stage = Stage { name: "output record", version: 1 };

/// A missing or truncated entry: a miss rather than an error.
fn is_absent(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::UnexpectedEof)
}

#[cfg(test)]
mod tests {
    use sapphire_assets::mesh::PositionFormat;

    use super::*;
    use crate::bake::OutlineSettings;
    use crate::meta::MeshSettings;
    use crate::optimize::{LodLevel, LodSettings};
    use crate::test_util::TempDir;

    const RECIPE: Recipe = Recipe {
        importer: Stage { name: "gltf", version: 1 },
        cooker: Stage { name: "smesh", version: 1 },
        format: 1,
        extension: "smesh",
    };

    fn settings(weld_tolerance: f32) -> ImportSettings {
        let outline = OutlineSettings::with_weld_tolerance(weld_tolerance).unwrap();
        ImportSettings::Gltf(MeshSettings { outline, ..MeshSettings::default() })
    }

    fn file(path: &str, contents: &[u8]) -> Dependency {
        Dependency::File { path: path.to_owned(), hash: blake3::hash(contents) }
    }

    #[test]
    fn keys_change_with_every_input() {
        let other_asset = Dependency::Asset { id: AssetId::from_bytes([1; 16]), key: CacheKey([2; 32]) };
        let dependencies = [file("mesh.bin", b"buffer"), other_asset.clone()];
        let (default_settings, coarse_settings) = (settings(1e-4), settings(1e-2));
        let base = KeyInputs {
            source: blake3::hash(b"source"),
            recipe: &RECIPE,
            settings: &default_settings,
            cook: Cook::Desktop,
            dependencies: &dependencies,
        };
        let key = CacheKey::new(&base);
        assert_eq!(CacheKey::new(&base), key, "deterministic");
        let reordered = [other_asset.clone(), file("mesh.bin", b"buffer"), file("mesh.bin", b"buffer")];
        assert_eq!(CacheKey::new(&KeyInputs { dependencies: &reordered, ..base }), key, "a set");

        let recipe = |edit: fn(&mut Recipe)| {
            let mut recipe = RECIPE;
            edit(&mut recipe);
            recipe
        };
        let recipes = [
            recipe(|r| r.importer.version = 2),
            recipe(|r| r.importer.name = "fbx"),
            recipe(|r| r.cooker.version = 2),
            recipe(|r| r.cooker.name = "smesh2"),
            recipe(|r| r.format = 2),
        ];
        let dependency_sets = [
            vec![file("mesh.bin", b"edited"), other_asset.clone()],
            vec![file("other.bin", b"buffer"), other_asset.clone()],
            vec![file("mesh.bin", b"buffer")],
            vec![
                file("mesh.bin", b"buffer"),
                Dependency::Asset { id: AssetId::from_bytes([1; 16]), key: CacheKey([3; 32]) },
            ],
            vec![
                file("mesh.bin", b"buffer"),
                Dependency::Asset { id: AssetId::from_bytes([4; 16]), key: CacheKey([2; 32]) },
            ],
        ];
        // Every mesh setting: the bake's weld, the LOD chain (each field of a level, the level
        // count, the mobile skip and the border lock), the position format and the material
        // bindings.
        fn mesh_settings(edit: impl FnOnce(&mut MeshSettings)) -> ImportSettings {
            let mut mesh = MeshSettings::default();
            edit(&mut mesh);
            ImportSettings::Gltf(mesh)
        }
        let level = |triangle_ratio, max_error| LodLevel { triangle_ratio, max_error };
        let mesh_variants = [
            mesh_settings(|m| m.lods = LodSettings::none()),
            mesh_settings(|m| m.lods = LodSettings::none().lock_border(true)),
            mesh_settings(|m| m.lods = LodSettings::authored(0)),
            mesh_settings(|m| m.lods = LodSettings::new(vec![level(0.5, 0.002)], 1).unwrap()),
            mesh_settings(|m| m.lods = LodSettings::new(vec![level(0.4, 0.002)], 0).unwrap()),
            mesh_settings(|m| m.lods = LodSettings::new(vec![level(0.5, 0.003)], 0).unwrap()),
            mesh_settings(|m| m.lods = LodSettings::new(vec![level(0.5, 0.002)], 0).unwrap()),
            mesh_settings(|m| m.lods = LodSettings::default().lock_border(true)),
            mesh_settings(|m| m.position_format = PositionFormat::Float32),
            mesh_settings(|m| {
                m.materials.insert("Skin".into(), AssetId::from_bytes([5; 16]));
            }),
        ];
        let mut variants = vec![
            KeyInputs { source: blake3::hash(b"edited source"), ..base },
            KeyInputs { settings: &coarse_settings, ..base },
            KeyInputs { cook: Cook::Mobile, ..base },
        ];
        variants.extend(mesh_variants.iter().map(|settings| KeyInputs { settings, ..base }));
        variants.extend(recipes.iter().map(|recipe| KeyInputs { recipe, ..base }));
        variants.extend(dependency_sets.iter().map(|dependencies| KeyInputs { dependencies, ..base }));

        let mut keys: Vec<CacheKey> = variants.iter().map(CacheKey::new).collect();
        keys.push(key);
        let count = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), count, "every input changes the key");
    }

    #[test]
    fn packer_keys_change_with_every_input() {
        let (cooked, packer) = (blake3::hash(b"cooked"), Stage { name: "spack", version: 1 });
        let key = CacheKey::packed(&cooked, AssetKind::Mesh, packer, Codec::Zstd, 19);
        assert_eq!(CacheKey::packed(&cooked, AssetKind::Mesh, packer, Codec::Zstd, 19), key, "deterministic");
        let mut keys = vec![
            key,
            CacheKey::packed(&blake3::hash(b"recooked"), AssetKind::Mesh, packer, Codec::Zstd, 19),
            CacheKey::packed(&cooked, AssetKind::Mesh, Stage { version: 2, ..packer }, Codec::Zstd, 19),
            CacheKey::packed(&cooked, AssetKind::Mesh, Stage { name: "spack2", ..packer }, Codec::Zstd, 19),
            CacheKey::packed(&cooked, AssetKind::Mesh, packer, Codec::Lz4, 19),
            CacheKey::packed(&cooked, AssetKind::Mesh, packer, Codec::Zstd, 3),
            CacheKey::packed(&cooked, AssetKind::Texture, packer, Codec::Zstd, 19),
        ];
        let (a, b) = (AssetId::from_bytes([1; 16]), AssetId::from_bytes([2; 16]));
        let other = CacheKey([9; 32]);
        let pack = CacheKey::pack(packer, "shared", &[(a, key), (b, other)], &[], &[]);
        assert_eq!(CacheKey::pack(packer, "shared", &[(a, key), (b, other)], &[], &[]), pack);
        keys.extend([
            pack,
            CacheKey::pack(packer, "zone", &[(a, key), (b, other)], &[], &[]),
            CacheKey::pack(packer, "shared", &[(a, key)], &[], &[]),
            CacheKey::pack(packer, "shared", &[(a, key), (b, key)], &[], &[]),
            CacheKey::pack(packer, "shared", &[(a, key), (AssetId::from_bytes([3; 16]), other)], &[], &[]),
            CacheKey::pack(Stage { version: 2, ..packer }, "shared", &[(a, key), (b, other)], &[], &[]),
            CacheKey::pack(packer, "shared", &[(a, key), (b, other)], &[1], &[]),
            CacheKey::pack(packer, "shared", &[(a, key), (b, other)], &[], &[(a, "swing")]),
            CacheKey::pack(packer, "shared", &[(a, key), (b, other)], &[], &[(a, "thrust")]),
        ]);
        let count = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), count, "every input changes the key");
    }

    #[test]
    fn only_the_encoder_and_its_consumers_need_host_specific_keys() {
        let settings = settings(1e-4);
        let host_key = |architecture, cooker, dependencies: &[Dependency]| {
            CacheKey::for_host(
                &KeyInputs {
                    source: blake3::hash(b"same source"),
                    recipe: &Recipe { cooker, ..RECIPE },
                    settings: &settings,
                    cook: Cook::Desktop,
                    dependencies,
                },
                architecture,
            )
        };
        assert_eq!(host_key("x86_64", RECIPE.cooker, &[]), host_key("aarch64", RECIPE.cooker, &[]));
        for cooker in [crate::texture::COOKER, crate::effect_sheet::COOKER] {
            let [x86, arm] = ["x86_64", "aarch64"].map(|arch| host_key(arch, cooker, &[]));
            assert_ne!(x86, arm);
            let consumer = |key| {
                host_key(
                    "aarch64",
                    RECIPE.cooker,
                    &[Dependency::Asset { id: AssetId::from_bytes([1; 16]), key }],
                )
            };
            assert_ne!(consumer(x86), consumer(arm));
        }
    }

    #[test]
    fn keys_are_the_same_on_every_machine() {
        let default_settings = settings(1e-4);
        let key = CacheKey::new(&KeyInputs {
            source: blake3::hash(b"source"),
            recipe: &RECIPE,
            settings: &default_settings,
            cook: Cook::Mobile,
            dependencies: &[file("mesh.bin", b"buffer")],
        });
        // Recorded once. A change here means every cache, local or shared, misses.
        assert_eq!(key.to_string(), "3866952893580df897ddb940feaf7755e79ab80fa8903340cf666d3b9ad46dbd");
    }

    #[test]
    fn entries_round_trip_and_damaged_ones_miss() {
        let dir = TempDir::new("cache_entries");
        let cache = Cache::new(dir.path().join("cache"));
        let (key, other) = (CacheKey([0xab; 32]), CacheKey([0xcd; 32]));
        assert_eq!(cache.get(&key).unwrap(), None);
        assert_eq!(cache.output_hash(&key).unwrap(), None);

        cache.put(&key, b"cooked bytes").unwrap();
        assert_eq!(cache.get(&key).unwrap().as_deref(), Some(&b"cooked bytes"[..]));
        assert_eq!(cache.output_hash(&key).unwrap(), Some(blake3::hash(b"cooked bytes")));
        assert_eq!(cache.get(&other).unwrap(), None);
        let path = cache.entry_path(&key);
        assert!(path.starts_with(dir.path().join("cache/ab")));
        let leftovers = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(leftovers, 1, "no temporary files are left behind");

        // A flipped payload byte or a truncated entry is a miss, and `put` repairs it.
        let mut entry = fs::read(&path).unwrap();
        *entry.last_mut().unwrap() ^= 1;
        fs::write(&path, &entry).unwrap();
        assert_eq!(cache.get(&key).unwrap(), None);
        fs::write(&path, &entry[..20]).unwrap();
        assert_eq!((cache.get(&key).unwrap(), cache.output_hash(&key).unwrap()), (None, None));
        fs::write(&path, b"not an entry at all, but long enough to hold a header").unwrap();
        assert_eq!((cache.get(&key).unwrap(), cache.output_hash(&key).unwrap()), (None, None));
        cache.put(&key, b"cooked again").unwrap();
        assert_eq!(cache.get(&key).unwrap().as_deref(), Some(&b"cooked again"[..]));
    }

    #[test]
    fn payload_length_is_checked_before_allocation_and_empty_entries_work() {
        let dir = TempDir::new("cache_exact_length");
        let cache = Cache::new(dir.path());
        let key = CacheKey([0xee; 32]);
        cache.put(&key, b"").unwrap();
        assert_eq!(cache.get(&key).unwrap(), Some(Vec::new()));
        let path = cache.entry_path(&key);
        let mut entry = fs::read(&path).unwrap();
        entry[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
        fs::write(&path, &entry).unwrap();
        assert_eq!(cache.get(&key).unwrap(), None);
        cache.put(&key, b"payload").unwrap();
        let mut entry = fs::read(&path).unwrap();
        entry.push(0);
        fs::write(&path, &entry).unwrap();
        assert_eq!(cache.get(&key).unwrap(), None, "trailing bytes are corruption");
        entry.truncate(ENTRY_HEADER_LEN + 3);
        fs::write(&path, &entry).unwrap();
        assert_eq!(cache.get(&key).unwrap(), None, "valid header, truncated payload");
    }

    /// A key from one byte, for a store's tests.
    fn key_of(n: u8) -> CacheKey {
        CacheKey([n; 32])
    }

    /// Sets the entry for `key`'s last use to `seconds` after 2026-01-01.
    fn last_used(cache: &Cache, key: &CacheKey, seconds: u64) {
        let file = fs::File::options().write(true).open(cache.entry_path(key)).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_767_225_600 + seconds)).unwrap();
    }

    #[test]
    fn simultaneous_prunes_only_count_entries_they_remove() {
        let dir = TempDir::new("concurrent_prune");
        {
            let earlier = Cache::new(dir.path());
            for n in 0..32 {
                earlier.put(&key_of(n), &[n]).unwrap();
            }
        }
        let cache = Cache::new(dir.path());
        let start = std::sync::Barrier::new(2);
        let prune = || {
            start.wait();
            cache.prune(0).unwrap()
        };
        let (a, b) = std::thread::scope(|scope| {
            let other = scope.spawn(prune);
            (prune(), other.join().unwrap())
        });
        assert_eq!(a.entries + b.entries, 32);
        assert_eq!(a.bytes + b.bytes, 32 * (ENTRY_HEADER_LEN as u64 + 1));
        assert_eq!(a.kept + b.kept, 0);
    }

    #[test]
    fn pruning_removes_the_least_recently_used_and_never_what_the_cook_used() {
        let dir = TempDir::new("cache_prune");
        let entry = ENTRY_HEADER_LEN as u64 + 1000;
        {
            let earlier = Cache::new(dir.path());
            for n in 0..10 {
                earlier.put(&key_of(n), &[n; 1000]).unwrap();
                last_used(&earlier, &key_of(n), u64::from(n));
            }
            // Another cook's temporary file isn't an entry.
            fs::write(dir.path().join("00/stray.tmp"), b"half written").unwrap();
            // Nor is a killed cook's, which goes once it's old.
            for (name, days) in [(".entry.7-0.tmp", 0), (".entry.7-1.tmp", 2)] {
                let file = fs::File::create(dir.path().join("00").join(name)).unwrap();
                let written = sapphire_time::calendar_seconds() - days * 86_400;
                file.set_modified(UNIX_EPOCH + Duration::from_secs(written)).unwrap();
            }
        }
        // A later cook, which reads the two oldest and writes one more.
        let cache = Cache::new(dir.path());
        assert_eq!(cache.get(&key_of(0)).unwrap(), Some(vec![0; 1000]));
        assert!(cache.output_hash(&key_of(1)).unwrap().is_some());
        cache.put(&key_of(10), &[10; 1000]).unwrap();
        let pruned = cache.prune(5 * entry).unwrap();
        assert_eq!(pruned, Pruned { entries: 6, bytes: 6 * entry, kept: 5 * entry, used: 3 * entry });
        let held = |n| cache.entry_path(&key_of(n)).exists();
        assert!([0, 1, 10].into_iter().all(held), "what the cook used stays");
        assert!((2..8).all(|n| !held(n)), "the least recently used go first");
        assert!((8..10).all(held), "and only until the store is small enough");
        assert!(dir.path().join("00/stray.tmp").exists());
        assert!(dir.path().join("00/.entry.7-0.tmp").exists(), "a cook may be writing it");
        assert!(!dir.path().join("00/.entry.7-1.tmp").exists(), "whoever wrote it is long gone");

        // A size smaller than what the cook used keeps what it used, and nothing else.
        let pruned = cache.prune(0).unwrap();
        assert_eq!(pruned, Pruned { entries: 2, bytes: 2 * entry, kept: 3 * entry, used: 3 * entry });
        assert_eq!((0..=255).filter(|&n| held(n)).collect::<Vec<u8>>(), [0, 1, 10]);
    }

    #[test]
    fn a_hit_sets_an_old_entrys_last_use_to_when_the_cook_began_once() {
        let dir = TempDir::new("cache_touch");
        let (old, recent) = (key_of(1), key_of(2));
        {
            let earlier = Cache::new(dir.path());
            earlier.put(&old, b"old").unwrap();
            earlier.put(&recent, b"recent").unwrap();
            last_used(&earlier, &old, 0);
        }
        let cache = Cache::new(dir.path());
        let modified = |key| fs::metadata(cache.entry_path(key)).unwrap().modified().unwrap();
        let recent_before = modified(&recent);
        let began = UNIX_EPOCH + Duration::from_secs(cache.store.opened);
        assert!(cache.get(&old).unwrap().is_some());
        assert_eq!(modified(&old), began, "an entry last used long ago is used now");
        assert!(cache.output_hash(&recent).unwrap().is_some());
        assert_eq!(modified(&recent), recent_before, "one used within the hour isn't written to");
        // Once a cook: a second hit doesn't write again.
        last_used(&cache, &old, 5);
        assert!(cache.get(&old).unwrap().is_some());
        assert_ne!(modified(&old), began);
    }

    /// A cook's outputs' record answers for each entry it holds while that entry is there, and sets an old one's
    /// last use as a hit does; what it doesn't hold, or an entry too short for a header, is asked of the entry
    /// (M6 C11c).
    #[test]
    fn the_outputs_record_answers_for_entries_that_are_there() {
        let dir = TempDir::new("cache_record");
        let out = dir.path().join("loose");
        let (kept, short, gone, unrecorded) = (key_of(1), key_of(2), key_of(3), key_of(4));
        {
            let earlier = Cache::new(dir.path().join("cache"));
            for (key, bytes) in
                [(kept, &b"kept"[..]), (short, b"short"), (gone, b"gone"), (unrecorded, b"new")]
            {
                earlier.put(&key, bytes).unwrap();
            }
            let empty = earlier.output_record(&out, "desktop").unwrap();
            assert!(empty.hashes.is_empty());
            let rows = [kept, short, gone].map(|key| (key, earlier.output_hash(&key).unwrap().unwrap()));
            earlier.record_outputs(&empty, rows.into_iter()).unwrap();
            last_used(&earlier, &kept, 0);
        }
        let cache = Cache::new(dir.path().join("cache"));
        let record = cache.output_record(&out, "desktop").unwrap();
        assert_eq!(record.hashes.len(), 3);
        assert!(cache.output_record(&out, "mobile").unwrap().hashes.is_empty(), "a cook's own");
        fs::write(cache.entry_path(&short), b"cut").unwrap();
        fs::remove_file(cache.entry_path(&gone)).unwrap();
        let answers =
            [kept, short, gone, unrecorded].map(|key| cache.recorded_output_hash(&key, &record).unwrap());
        let hash = |bytes: &[u8]| Some(blake3::hash(bytes));
        assert_eq!(answers, [hash(b"kept"), None, None, hash(b"new")]);
        let began = UNIX_EPOCH + Duration::from_secs(cache.store.opened);
        let modified = fs::metadata(cache.entry_path(&kept)).unwrap().modified().unwrap();
        assert_eq!(modified, began, "an entry last used long ago is used now");

        // The same rows leave the record as it is; others replace it.
        let entry = cache.entry_path(record.key.as_ref().unwrap());
        let written = fs::metadata(&entry).unwrap().modified().unwrap();
        let same = record.hashes.iter().map(|(key, hash)| (*key, *hash));
        cache.record_outputs(&record, same).unwrap();
        assert_eq!(fs::metadata(&entry).unwrap().modified().unwrap(), written);
        cache.record_outputs(&record, std::iter::once((unrecorded, blake3::hash(b"new")))).unwrap();
        let again = cache.output_record(&out, "desktop").unwrap();
        assert_eq!(again.hashes, HashMap::from([(unrecorded, blake3::hash(b"new"))]));
    }

    #[test]
    fn every_cache_of_one_store_shares_its_record_while_one_lives() {
        let dir = TempDir::new("cache_shared");
        // Not made yet, and spelled two ways: one record.
        let store = dir.path().join("store");
        let first = Cache::new(&store);
        let second = Cache::new(dir.path().join("other/../store"));
        assert!(Arc::ptr_eq(&first.store, &second.store));
        second.put(&key_of(1), b"put by the second").unwrap();
        drop(second);
        assert!(first.store.used.lock().unwrap().contains(&key_of(1)));
        drop(first);
        assert!(Cache::new(&store).store.used.lock().unwrap().is_empty(), "a new run starts afresh");
    }

    #[test]
    fn sizes_read_as_bytes_or_with_a_binary_unit() {
        let size = |text: &str| text.parse::<Size>().map(|Size(bytes)| bytes).ok();
        assert_eq!(size("4096"), Some(4096));
        assert_eq!(size("500M"), Some(500 << 20));
        assert_eq!(size("10G"), Some(10 << 30));
        assert_eq!(size("10GiB"), Some(10 << 30));
        assert_eq!(size("2tb"), Some(2 << 40));
        assert_eq!(size("64K"), Some(64 << 10));
        assert_eq!(size("12B"), Some(12));
        for bad in ["", "G", "1.5G", "-1", "10X", "99999999999T"] {
            assert_eq!(size(bad), None, "{bad:?}");
        }
    }
}
