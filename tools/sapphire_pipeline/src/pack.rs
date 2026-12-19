//! Packing, the pipeline's last stage (spec §5.27, M1 A4): a cook's outputs into packs, the
//! files content ships in. The format, its writer and reader are `sapphire_assets::pack`'s.
//!
//! [`pack_cooked`] takes a [`CookReport`], which gives every asset's ID, cooked file and cache
//! key, and writes one pack per group into a directory of its own, holding nothing but packs and
//! their [notices](#notices): what `cargo xtask` bundles into apps and points desktop runs at. Each
//! asset goes in exactly as the cook wrote it, with its kind (from the cooked format's extension) and
//! the assets it references, read from its bytes by the runtime's own check
//! ([`AssetKind::references`]), as dependencies. A mesh goes in with what each of its slots draws through
//! ([`PipelineKey`], M3 K1), from its materials wherever they're packed, and a costume or skin variant with what
//! its re-materialled slots draw through over its base (M6 W19), so a load declares every look a kind can wear;
//! nothing else has any. Packs are
//! deterministic: the same cooked assets make the same bytes.
//!
//! # Groups
//!
//! Spec §5.10 groups packs per zone, per character and per encounter, plus one shared pack. The
//! rule: each is a root, and its pack holds what it alone reaches through dependencies; an asset two
//! roots reach goes in the shared pack, which every app mounts first, so a root's pack only ever
//! depends on itself and the shared pack. Zones are the roots so far (M3 W1, `groups`), and an encounter
//! is reached from its zone, so it goes in that zone's pack (M3 B2): characters aren't documents with a pack
//! of their own yet, so everything else goes in [`SHARED`], but for sound.
//!
//! A zone reaches further than it depends: loading one doesn't load its cells' meshes
//! ([`AssetKind::reach`]), but they ship with it. Which pack an asset goes in is decided like so. An
//! asset no zone reaches, or two do, is shared. So is whatever a shared asset reaches, even if only
//! one zone does too, as the shared pack can't lean on a zone's. Anything else is its one zone's, in
//! `zone_<stem>` ([`sapphire_zone::pack_name`]), with the zone itself. An asset named only by code (the
//! look-dev scene's plants, say) reaches the app from nothing a pack can see, so were one zone all that
//! names it, it would move to that zone's pack and leave every other app without it:
//! [`check_code_names`] fails the cook instead, naming the line ([`crate::code_names`]). Give the zone a
//! copy of its own, or name the asset through the zone. A zone's navmesh is named by that zone alone, so
//! it's always in that zone's pack. So are its shapes' meshes in an editor's cook, which nothing names but
//! an editor that knows the zone: whatever a zone's source cooks to is a root of its pack, as the zone is.
//! Its ambient characters (M5 C10) are one of those, and reach their cast's meshes and their graph, so a cast
//! only that zone has ships in its pack; what they name from another tree (the benchmark's district names
//! the shipped content's) is left out of the walk.
//!
//! Sounds and cues go in [`AUDIO`] ([`group`], M2 E1), and scores and voice lines with them (M3 A1), but
//! for each language's voice: its lines are a root of `vo_<locale>` (M6 U11, [`voice::pack_name`]), which
//! holds them, their cues and their sounds, so an app mounts the language it speaks and a patch to one
//! language's voice moves no other pack. What two languages' lines share, scores use or zones name
//! directly stays in [`AUDIO`].
//! The content tree holds about 280 sounds, about 3 MB against the shared pack's 23 MB, and nothing
//! yet says which a game needs. A pack of their own
//! leaves the shared pack byte for byte as it was, so a capture or a bench mounts and reads none of
//! it: an app that plays no sound pays for none but the file's place in its bundle. When cues have
//! roots, the sounds nothing reaches drop out.
//!
//! String tables go in [`LOC`] (M3 V2), for the same reason: an app that shows no text pays for none of
//! them, and every locale's table is wanted whichever zones a game holds. A table reaches nothing and no
//! zone reaches a table, so zones never draw one into their packs.
//!
//! UI documents go in [`UI`] (M3 U4), for the same reason: a screen's change leaves the shared pack
//! alone. A document reaches nothing and no zone reaches one.
//!
//! Font chains go in [`FONTS`], and each font in the pack its sidecar names, which it carries in its
//! cooked file (M3 U3, [`crate::font`]). That can be a zone's own pack, but never [`SHARED`], [`AUDIO`],
//! [`LOC`] or [`UI`], whose bytes a font's change must not move. No zone reaches a font or a chain, so what
//! zones reach never moves one.
//!
//! # Parts
//!
//! A pack whose file would hold more than [`PART_CAP`] (128 MiB) is cut into parts (M6 K2), each a file of
//! `sapphire_assets::pack`'s layout ("Parts" there) of at most that, mounted together by the pack's name. A
//! patch replaces the parts whose bytes it changes, so what an install writes, the room it asks for and the
//! disk it holds go with the parts a patch touches rather than the pack: before parts, a 5.6 MB patch to the
//! benchmark's 1.12 GB district rewrote and hashed the whole pack (M5 M7).
//!
//! The cut has to keep a small change in one part, so it never depends on where an asset falls in an order
//! that its neighbours' sizes shift. Assets go by units: a texture with its levels, which a change to the
//! texture cooks again together, and every other asset alone. A unit goes in the bucket the first bits of its
//! ID's blake3 hash name, and a pack takes the fewest buckets, a power of two, in which every bucket fits the
//! cap; each bucket is a part, in bucket order, an empty one an empty part, so emptying a bucket or filling an
//! empty one moves no other part. A unit too large to share a part (a texture of over 128 MiB with its levels)
//! is a part alone, after them, in ID order. If no such cut fits the manifest, the largest units of
//! overflowing buckets also go alone, keeping textures together. Every part's header holds the count and the cut's stamp (the
//! bucket count and the units alone, so parts of two cuts never mount as one), so an edit that changes the
//! count or the stamp rewrites every part, as a format change does, and its patch installs the whole pack: one
//! that changes the bucket count, when a bucket outgrows the cap, or adds or removes a unit alone. A
//! patch-sized edit seldom does. Parts hold between about a quarter and all of the cap: a pack of 1.04 GiB in
//! 16 buckets would hold about 66 MiB a part. A pack that fits is one part, under its own name, and a cook of
//! `content/` cuts none. A cook's parts, every pack's together, are at most a release manifest's packs, and a
//! part's name at most its name length.
//!
//! # Notices
//!
//! A font's license can require every build that ships it to ship the license too: the OFL's second
//! condition does. So a cook that packs fonts writes [`NOTICES`] beside the packs, each family with its
//! license as its authors wrote it, and since every bundler copies this directory whole, a build meets
//! it at `content/NOTICES.txt`. It's written only when it changes, and goes with the last font.
//!
//! That's the fonts' half. The other half, the licences of the crates the app links and FSR 1's, is the
//! bundle's own `NOTICES.txt` beside `content/`, which `xtask` writes for each build's target and features
//! (M6 X6): a cook serves several platforms and can't know what each links, and the release manifest that
//! names this directory's files stays as the cook wrote it.
//!
//! # Codecs
//!
//! Blocks are compressed by kind ([`codec`]): **zstd** at level [`ZSTD_LEVEL`] for textures and
//! meshes, the bulk of a pack, loaded at zone and character transitions where install and
//! download size matter most (on the M5, level 19 stores a cooked mesh at 0.37 of its size and BC7
//! or ASTC textures at 0.66–0.69, against lz4's 0.63 and 0.86–0.88); **lz4** for materials, small
//! and decoded mid-play when live link or hot reload swaps one, for rigs, skeletons and clips,
//! animation's data, loaded with a character swapping in: zstd's 4–5× slower decoding buys little
//! there, and for cues and font chains; **none** for sounds, whose Vorbis doesn't compress further.
//! Fonts take zstd, as they load once, with the app, and outlines compress well. A block that
//! doesn't shrink by 1/64 is stored raw either way.
//!
//! # Caching
//!
//! Compressing is the slow part (zstd 19 runs at 13–20 MB/s a core), so each asset's encoding is
//! cached in the content cache under [`CacheKey::packed`]: the cooked bytes' hash, their kind, the
//! packer and the codec. A pack records its own hash under [`CacheKey::pack`], over its assets' IDs and packed
//! keys, so an unchanged pack is checked by hashing the file, without reading any encoding. A
//! changed asset re-encodes alone, and a pack deleted or edited by hand is rebuilt from cached
//! encodings. A pack is written only when its bytes change, and files in the directory that no
//! pack claims are removed (stale packs, temporary files, and the loose cooked files that shipped
//! before packs). A pack directory that holds cooked files, which pruning would delete, is refused.
//!
//! What each asset reaches and what each mesh draws through are kept per asset, and also as one table
//! each for the whole cook ([`CacheKey::table`], M6 C11c), keyed by every row's own inputs in order:
//! a cook of nothing new reads two entries rather than one an asset (a `budget` cook's few thousand), and
//! a table missing or damaged is made from the assets' own entries.
//!
//! **A report describes files that must still be there.** Every cooked file is hashed against its
//! report before either cache is asked, so a file edited or gone since its cook is refused the same
//! way, by name, however warm the cache: what a run says never hangs on what an earlier run left. It
//! costs an unchanged pack one read of its cooked files on every worker, about 50 ms of a warm cook's
//! 650 on the M5 under load.
//!
//! Missing encodings run on at most four workers, with one job per content key. A lone or
//! dominant zstd job can use the budget for its independent blocks. The remaining jobs run
//! side by side. Results and errors are consumed in asset-ID order. The worker limit bounds
//! zstd's compression contexts and source buffers while leaving the host usable during a cook.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use unicode_width::UnicodeWidthStr;

use crate::code_names::CodeName;
use sapphire_assets::font::{FONTS_PACK, Font};
use sapphire_assets::manifest;
use sapphire_assets::material::Material;
use sapphire_assets::mesh::Mesh;
use sapphire_assets::pack::{self as format, Codec, PACK_EXTENSION, PackAsset};
use sapphire_assets::texture_level::{self, TextureLevel};
use sapphire_assets::variant::Variant;
use sapphire_assets::voice::{self, VoiceLines};
use sapphire_assets::{AssetError, AssetId, AssetKind, PipelineKey, SlotMaterial};
use sapphire_serialize::cooked::AlignedVec;
use sapphire_serialize::postcard;

use crate::cache::{Cache, CacheError, CacheKey, Role, Stage, StatCache};
use crate::cook::{self, CookError, CookReport, CookedAsset};
use crate::zone;

/// The packer as cache keys know it. Its name carries the encoders' versions, which a test keeps
/// in step with `Cargo.lock`: a new zstd or lz4_flex may compress differently, so it re-encodes
/// everything. Bump the version when the codec policy, block encoding or pack layout changes.
pub const PACKER: Stage = Stage { name: "spack (zstd 1.5.7, lz4_flex 0.14.0)", version: 9 };

/// The most bytes a pack's file holds: a pack larger is cut into parts (see "Parts" in the [module docs](self)).
pub const PART_CAP: u64 = 128 << 20;

/// What a cooked asset reaches, as cache keys know it. Bump the version whenever that changes for the
/// same bytes ([`AssetKind::reach`]).
pub(crate) const REACH: Stage = Stage { name: "pack reach", version: 2 };

/// What reads a mesh's or a variant's pipeline keys, as cache keys know it. Bump the version whenever they change
/// for the same bytes ([`PipelineKey::of_mesh`], [`PipelineKey::of_variant`]).
const PIPELINE_KEYS: Stage = Stage { name: "pack pipeline keys", version: 2 };

/// zstd's level for pack blocks. Encoding is cached, and decoding speed barely depends on the
/// level, so packs take the best ratio short of zstd's slower "ultra" levels.
pub const ZSTD_LEVEL: i32 = 19;

/// The pack every asset goes in until groups have roots (see the [module docs](self)).
pub const SHARED: &str = "shared";

/// The pack sounds and cues go in (see the [module docs](self)).
pub const AUDIO: &str = sapphire_assets::sound::AUDIO_PACK;

/// The pack string tables go in (see the [module docs](self)).
pub const LOC: &str = "loc";

/// The pack font chains go in (see the [module docs](self)).
pub const FONTS: &str = FONTS_PACK;

/// The pack UI documents go in (see the [module docs](self)).
pub const UI: &str = sapphire_assets::ui::UI_PACK;

/// What the licenses of the fonts in a directory of packs are written to, beside the packs (see the
/// [module docs](self)).
pub const NOTICES: &str = "NOTICES.txt";

/// The pack an asset of `kind` goes in (see the [module docs](self)), but for a font, which says. A
/// file of no kind goes where the packer reports it.
pub fn group(kind: Option<AssetKind>) -> &'static str {
    match kind {
        Some(
            AssetKind::Sound | AssetKind::Cue | AssetKind::Score | AssetKind::VoiceLines | AssetKind::Mix,
        ) => AUDIO,
        Some(AssetKind::Strings) => LOC,
        Some(AssetKind::Font | AssetKind::FontChains) => FONTS,
        Some(AssetKind::Ui) => UI,
        _ => SHARED,
    }
}

/// The codec a kind's blocks are compressed with (see the [module docs](self)).
pub fn codec(kind: AssetKind) -> Codec {
    match kind {
        AssetKind::Mesh
        | AssetKind::Texture
        | AssetKind::TextureLevel
        | AssetKind::ProbeGrid
        | AssetKind::ReflectionProbes
        | AssetKind::Font
        | AssetKind::EffectSheet => Codec::Zstd,
        AssetKind::Material
        | AssetKind::Rig
        | AssetKind::Skeleton
        | AssetKind::Clip
        | AssetKind::Colliders
        | AssetKind::Cue
        | AssetKind::MoveSet
        | AssetKind::AnimGraph
        | AssetKind::Zone
        | AssetKind::Strings
        | AssetKind::FontChains
        | AssetKind::NavMesh
        | AssetKind::Timeline
        | AssetKind::Ui
        | AssetKind::Encounter
        | AssetKind::Script
        | AssetKind::Dialogue
        | AssetKind::Enemy
        | AssetKind::Playable
        | AssetKind::Motion
        | AssetKind::Ambient
        | AssetKind::Score
        | AssetKind::VoiceLines
        | AssetKind::Mix
        | AssetKind::Effects
        | AssetKind::Foliage
        | AssetKind::Scatter
        | AssetKind::WaterMesh
        | AssetKind::Variant
        | AssetKind::TerrainTile
        | AssetKind::TerrainLayers
        | AssetKind::Ragdoll
        | AssetKind::Shelter
        | AssetKind::Ambience => Codec::Lz4,
        AssetKind::Sound => Codec::None,
    }
}

/// The kind of a cooked file, from its format's extension.
pub fn kind(output: &Path) -> Option<AssetKind> {
    let extension = output.extension()?.to_str()?;
    AssetKind::ALL.into_iter().find(|kind| kind.extension() == extension)
}

/// Errors from packing. Each names the file it concerns.
#[derive(Debug, thiserror::Error)]
pub enum PackError {
    #[error(
        "{} would go in pack {pack}, as one zone is all that reaches it, but {}:{line} names it, so apps \
         that don't mount that zone would lose it: name it through the zone, or give the zone its own copy",
        source_path.display(),
        code.display()
    )]
    CodeNamedInZone { source_path: PathBuf, pack: String, code: PathBuf, line: usize },
    #[error("{} isn't a cooked format packs hold", path.display())]
    UnknownKind { path: PathBuf },
    #[error("cooked asset {} is invalid", path.display())]
    Invalid {
        path: PathBuf,
        #[source]
        source: AssetError,
    },
    #[error("{} references asset {id}, which no pack holds", path.display())]
    MissingDependency { path: PathBuf, id: AssetId },
    #[error(
        "zones {} and {} would share one pack: packs go by a zone's file name, so rename one",
        first.display(),
        second.display()
    )]
    ZoneNameClash { first: PathBuf, second: PathBuf },
    #[error(
        "{} and {} are both called the same: live tuning follows a move set by its file's name, so rename one",
        first.display(),
        second.display()
    )]
    MoveSetNameClash { first: PathBuf, second: PathBuf },
    #[error("{} changed after it was cooked; cook again", path.display())]
    Changed { path: PathBuf },
    #[error("pack {name} can't be named with a `.`, which marks a part's file: rename what it's named after")]
    PackName { name: String },
    #[error(
        "part {name}'s name is over {} bytes, which a release manifest refuses: give its pack a shorter name",
        manifest::MAX_NAME_LEN
    )]
    PartName { name: String },
    #[error(
        "the cook's packs are {files} files in parts, and a release names at most {}: cut fewer or larger packs",
        manifest::MAX_PACKS
    )]
    TooManyFiles { files: usize },
    #[error("the pack directory {} holds cooked file {}: packing would prune it", packs.display(), output.display())]
    Overlap { packs: PathBuf, output: PathBuf },
    #[error("failed to pack {}", path.display())]
    Format {
        path: PathBuf,
        #[source]
        source: format::PackError,
    },
    #[error("failed to read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Files(#[from] CookError),
    #[error(transparent)]
    Cache(#[from] CacheError),
}

/// What [`pack_cooked`] did with a pack.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackStatus {
    /// Laid out and written, or found byte-identical on disk.
    Packed,
    /// Its recorded hash matched the file, so no encoding was read and nothing written.
    UpToDate,
}

/// One pack of a [`PackReport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackedPack {
    pub name: String,
    pub path: PathBuf,
    pub assets: usize,
    /// The pack file's length.
    pub bytes: u64,
    /// Assets compressed by this run; the others came from the cache.
    pub encoded: usize,
    pub status: PackStatus,
}

/// What [`pack_cooked`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PackReport {
    pub packs: Vec<PackedPack>,
    /// Files removed from the pack directory.
    pub removed: Vec<PathBuf>,
    /// The licenses of the fonts in these packs, if there are any.
    pub notices: Option<PathBuf>,
}

/// Fails if an asset that code names (`names`) would leave the shared packs for a zone's. A zone itself
/// may be named: that's how an app opens it, and it mounts the pack that goes with it.
pub fn check_code_names(
    report: &CookReport,
    cache: Option<&Path>,
    names: &[CodeName],
) -> Result<(), PackError> {
    let cache = cache.map(Cache::new);
    let (font_packs, _) = fonts(report)?;
    let groups = groups(report, &font_packs, cache.as_ref(), None)?;
    let by_id: HashMap<AssetId, &CodeName> = names.iter().map(|name| (name.id, name)).collect();
    let is_zone = |asset: &&CookedAsset| kind(&asset.output) == Some(AssetKind::Zone);
    let zone_packs: HashSet<String> = report
        .assets
        .iter()
        .filter(is_zone)
        .map(|asset| sapphire_zone::pack_name(zone::stem(&asset.source)))
        .collect();
    for (pack, assets) in &groups {
        if !zone_packs.contains(pack) {
            continue;
        }
        for asset in assets {
            if kind(&asset.output) != Some(AssetKind::Zone)
                && let Some(name) = by_id.get(&asset.id)
            {
                return Err(PackError::CodeNamedInZone {
                    source_path: asset.source.clone(),
                    pack: pack.clone(),
                    code: name.path.clone(),
                    line: name.line,
                });
            }
        }
    }
    Ok(())
}

/// Packs every asset of `report` into `out` (see the [module docs](self)), caching encodings in
/// the content cache at `cache` if given. The caller serializes cooks and packs targeting
/// the same output tree (xtask holds that tree's content lock). Publication is atomic per
/// file; the directory is not a transaction across packs, notices and pruning.
pub fn pack_cooked(report: &CookReport, out: &Path, cache: Option<&Path>) -> Result<PackReport, PackError> {
    pack_cooked_in_parts(report, out, cache, PART_CAP)
}

/// [`pack_cooked`], cutting a pack whose file would be over `cap` bytes into parts of at most `cap` (see
/// "Parts"): tests cut small packs.
pub(crate) fn pack_cooked_in_parts(
    report: &CookReport,
    out: &Path,
    cache: Option<&Path>,
    cap: u64,
) -> Result<PackReport, PackError> {
    // Pruning the pack directory would delete loose cooked files kept in it, including
    // symlink names whose targets lie elsewhere.
    if let Some(asset) = report.assets.iter().find(|asset| asset.output.starts_with(out)) {
        return Err(PackError::Overlap { packs: out.to_owned(), output: asset.output.clone() });
    }
    let resolved_out =
        resolved_path(out).map_err(|source| PackError::Read { path: out.to_owned(), source })?;
    // Each folder made canonical once (M6 C11c): a `budget` cook's 5,972 outputs live in a few hundred.
    let mut folders: HashMap<&Path, PathBuf> = HashMap::new();
    for asset in &report.assets {
        let read_error = |source| PackError::Read { path: asset.output.clone(), source };
        let parent =
            asset.output.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let folder = match folders.entry(parent) {
            Entry::Occupied(folder) => folder.into_mut(),
            Entry::Vacant(entry) => entry.insert(fs::canonicalize(parent).map_err(read_error)?),
        };
        let input_location = folder.join(asset.output.file_name().expect("cooked outputs have file names"));
        // Where the file itself leads: where it stands, unless it's a link.
        let link = fs::symlink_metadata(&asset.output).map_err(read_error)?.file_type().is_symlink();
        let resolved_input =
            if link { fs::canonicalize(&asset.output).map_err(read_error)? } else { input_location.clone() };
        if resolved_input.starts_with(&resolved_out) || input_location.starts_with(&resolved_out) {
            return Err(PackError::Overlap { packs: out.to_owned(), output: asset.output.clone() });
        }
    }
    let cache = cache.map(Cache::new);
    check_move_set_names(report)?;
    let ids: HashMap<AssetId, &CookedAsset> = report.assets.iter().map(|asset| (asset.id, asset)).collect();
    let (font_packs, licenses) = fonts(report)?;
    // A tree without zones reads what its meshes and variants reach alone, for what they draw through.
    let zoned = report.assets.iter().any(|asset| kind(&asset.output) == Some(AssetKind::Zone));
    let read = reaches(report, cache.as_ref(), !zoned)?;
    let reach = zoned.then(|| reach_map(report, &read));
    let groups = groups(report, &font_packs, cache.as_ref(), reach.as_ref())?;
    let pipeline_keys = pipeline_keys(&report.assets, &read, &ids, cache.as_ref())?;
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(4);
    // Keep the normal cuts whenever the whole release fits. Otherwise minimize parts across
    // all groups, so an early pack's empty buckets cannot crowd out a later one.
    let prepare = |compact| {
        let mut batch = Batch::new(cap, compact);
        let mut packs = Vec::with_capacity(groups.len());
        for (name, assets) in &groups {
            packs.extend(pack_group(
                name,
                assets,
                &ids,
                &pipeline_keys,
                out,
                cache.as_ref(),
                workers,
                &mut batch,
            )?);
        }
        Ok::<_, PackError>((batch, packs))
    };
    let (batch, packs) = prepare(false)?;
    let (batch, packs) = if packs.len() > manifest::MAX_PACKS {
        drop(batch);
        prepare(true)?
    } else {
        (batch, packs)
    };
    if packs.len() > manifest::MAX_PACKS {
        return Err(PackError::TooManyFiles { files: packs.len() });
    }
    batch.publish(cache.as_ref())?;
    let paths: HashSet<&Path> = packs.iter().map(|pack| pack.path.as_path()).collect();
    let mut extensions = vec![PACK_EXTENSION];
    extensions.extend(AssetKind::ALL.map(AssetKind::extension));
    let mut removed = cook::prune(out, &|path| paths.contains(path), &extensions)?;
    let notices = write_notices(out, &licenses, &mut removed)?;
    Ok(PackReport { packs, removed, notices })
}

/// Resolves existing ancestors too, so an output directory that has not been created yet
/// still cannot alias a cooked input through a symlink in one of its parents.
fn resolved_path(path: &Path) -> io::Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(path) => Ok(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent =
                path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
            let name = path.file_name().ok_or(error)?;
            Ok(resolved_path(parent)?.join(name))
        }
        Err(error) => Err(error),
    }
}

/// Brings the notices beside the packs up to date: a family's license, for each of `licenses`.
fn write_notices(
    out: &Path,
    licenses: &BTreeSet<(String, String)>,
    removed: &mut Vec<PathBuf>,
) -> Result<Option<PathBuf>, PackError> {
    let path = out.join(NOTICES);
    let read_error = |source| PackError::Read { path: path.clone(), source };
    if licenses.is_empty() {
        return match fs::remove_file(&path) {
            Ok(()) => {
                removed.push(path);
                Ok(None)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(read_error(error)),
        };
    }
    let mut text = String::from("The fonts in this build and the licenses they ship under.\n");
    for (family, license) in licenses {
        text.push_str(&format!("\n{family}\n{}\n\n{}\n", "=".repeat(family.width()), license.trim_end()));
    }
    let current = match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(read_error(error)),
    };
    if current.as_deref() != Some(text.as_bytes()) {
        cook::write_atomically(&path, text.as_bytes())?;
    }
    Ok(Some(path))
}

/// The pack each font says it goes in.
type FontPacks = HashMap<AssetId, String>;

/// A family and its license.
type License = (String, String);

/// The pack each font of `report` says it goes in, and every family with its license.
fn fonts(report: &CookReport) -> Result<(FontPacks, BTreeSet<License>), PackError> {
    let mut packs = HashMap::new();
    let mut licenses = BTreeSet::new();
    for asset in &report.assets {
        if kind(&asset.output) == Some(AssetKind::Font) {
            let bytes = read_cooked(asset)?;
            let font = Font::read(&bytes)
                .map_err(|source| PackError::Invalid { path: asset.output.clone(), source: source.into() })?;
            licenses.insert((font.family.to_string(), font.license.to_string()));
            packs.insert(asset.id, font.pack.to_string());
        }
    }
    Ok((packs, licenses))
}

/// Where a cook's assets go and what they reach, as packing reads them: what the asset index records
/// ([`crate::index`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout {
    /// The pack each asset goes in.
    pub packs: HashMap<AssetId, String>,
    /// What each asset that reaches anything reaches, by ID ([`AssetKind::reach`], and a texture its levels):
    /// a zone's ambient characters only what this cook holds, as another tree's cast ships with that tree.
    pub reach: Reach,
}

/// The pack each asset of `report` goes in and what each reaches, as [`pack_cooked`] packs them, from the
/// content cache at `cache` where it has what an asset reaches.
pub fn layout(report: &CookReport, cache: Option<&Path>) -> Result<Layout, PackError> {
    let cache = cache.map(Cache::new);
    let (font_packs, _) = fonts(report)?;
    let reach = reach_map(report, &reaches(report, cache.as_ref(), false)?);
    let packs = groups(report, &font_packs, cache.as_ref(), Some(&reach))?
        .into_iter()
        .flat_map(|(name, assets)| assets.into_iter().map(move |asset| (asset.id, name.clone())))
        .collect();
    Ok(Layout { packs, reach })
}

/// What each asset reaches, by ID.
pub type Reach = HashMap<AssetId, Vec<AssetId>>;

/// What each asset of `report` that may reach anything reaches as its bytes say ([`reach_of`]), by ID, or with
/// `drawn` only its meshes and variants, which a tree without zones reads for what they draw through alone: one
/// entry of the cache for the whole cook ([`CacheKey::table`], M6 C11c), keyed by each such asset's bytes
/// and kind in order, and made from each asset's own entry where it's missing. A `budget` cook asks for a few
/// thousand.
fn reaches(
    report: &CookReport,
    cache: Option<&Cache>,
    drawn: bool,
) -> Result<HashMap<AssetId, Vec<AssetId>>, PackError> {
    let read = |of: AssetKind| if drawn { of.has_pipeline_keys() } else { of.may_reach() };
    let reaching: Vec<(&CookedAsset, AssetKind)> = (report.assets.iter())
        .filter_map(|asset| kind(&asset.output).filter(|&of| read(of)).map(|of| (asset, of)))
        .collect();
    let rows: Vec<([u8; blake3::OUT_LEN], usize)> =
        reaching.iter().map(|(asset, of)| (*asset.output_hash.as_bytes(), of.index())).collect();
    let key = CacheKey::table("reach", REACH, &rows);
    let kept = match cache {
        Some(cache) => {
            cache.get(&key)?.and_then(|bytes| postcard::from_bytes::<Vec<Vec<AssetId>>>(&bytes).ok())
        }
        None => None,
    };
    let lists = match kept {
        Some(lists) if lists.len() == reaching.len() => lists,
        _ => {
            let lists = reaching
                .iter()
                .map(|&(asset, of)| reach_of(asset, of, cache))
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(cache) = cache {
                cache.put(&key, &postcard::to_allocvec(&lists).expect("asset IDs always encode"))?;
            }
            lists
        }
    };
    Ok(reaching.iter().map(|(asset, _)| asset.id).zip(lists).collect())
}

/// What each asset of `report` that reaches anything reaches (see [`Layout::reach`]), from what each reaches as
/// its bytes say, `read` ([`reaches`]).
fn reach_map(report: &CookReport, read: &HashMap<AssetId, Vec<AssetId>>) -> Reach {
    let by_id: HashMap<AssetId, &CookedAsset> = report.assets.iter().map(|asset| (asset.id, asset)).collect();
    let mut reach = HashMap::new();
    for asset in &report.assets {
        if let Some(of) = kind(&asset.output).filter(|of| of.may_reach()) {
            let mut reached = read[&asset.id].clone();
            // Ambient characters may name another tree's cast and graph: the benchmark's district names the
            // shipped content's, which its walk mounts beside its own (`zone`'s "Ambient characters"). What this
            // tree has ships with the zone.
            if of == AssetKind::Ambient {
                reached.retain(|id| by_id.contains_key(id));
            }
            reach.insert(asset.id, reached);
        }
        // What ships with an asset goes where it goes: a zone's trunks take its document's colliders (M6 G1b).
        if !asset.ships_with.is_empty() {
            reach.entry(asset.id).or_default().extend(&asset.ships_with);
        }
        // A texture's levels go where it goes: what reaches a texture reaches its levels (M5 M3).
        if kind(&asset.output) == Some(AssetKind::Texture) {
            let levels: Vec<AssetId> = (0..texture_level::MAX_LEVELS)
                .map(|level| TextureLevel::id(asset.id, level))
                .take_while(|id| {
                    by_id.get(id).is_some_and(|level| kind(&level.output) == Some(AssetKind::TextureLevel))
                })
                .collect();
            if !levels.is_empty() {
                reach.insert(asset.id, levels);
            }
        }
    }
    reach
}

/// Which pack each asset of `report` goes in (see the [module docs](self)), given the fonts' from
/// [`fonts`], and what its assets reach where the caller has read it already. A tree without zones reads no
/// further asset for this.
fn groups<'a>(
    report: &'a CookReport,
    font_packs: &FontPacks,
    cache: Option<&Cache>,
    reach: Option<&Reach>,
) -> Result<BTreeMap<String, Vec<&'a CookedAsset>>, PackError> {
    // Where an asset goes if no one zone holds it.
    let voices = voice_packs(report, cache)?;
    let home = |asset: &CookedAsset| {
        font_packs
            .get(&asset.id)
            .or_else(|| voices.get(&asset.id))
            .cloned()
            .unwrap_or_else(|| group(kind(&asset.output)).to_owned())
    };
    let is_zone = |asset: &&CookedAsset| kind(&asset.output) == Some(AssetKind::Zone);
    let zones: Vec<&CookedAsset> = report.assets.iter().filter(is_zone).collect();
    let mut groups: BTreeMap<String, Vec<&CookedAsset>> = BTreeMap::new();
    if zones.is_empty() {
        for asset in &report.assets {
            groups.entry(home(asset)).or_default().push(asset);
        }
        return Ok(groups);
    }

    // Each zone's pack, by its name folded to lowercase: one file where case doesn't count.
    let mut names: BTreeMap<String, &Path> = BTreeMap::new();
    let mut packs = HashMap::with_capacity(zones.len());
    for &asset in &zones {
        let name = sapphire_zone::pack_name(zone::stem(&asset.source));
        if let Some(first) = names.insert(name.to_lowercase(), &asset.source) {
            return Err(PackError::ZoneNameClash { first: first.to_owned(), second: asset.source.clone() });
        }
        packs.insert(asset.id, name);
    }

    let by_id: HashMap<AssetId, &CookedAsset> = report.assets.iter().map(|asset| (asset.id, asset)).collect();
    let read;
    let reach = match reach {
        Some(reach) => reach,
        None => {
            read = reach_map(report, &reaches(report, cache, false)?);
            &read
        }
    };
    let walk = |from: Vec<AssetId>| -> Result<HashSet<AssetId>, PackError> {
        let mut seen: HashSet<AssetId> = from.iter().copied().collect();
        let mut stack = from;
        while let Some(id) = stack.pop() {
            for &next in reach.get(&id).map_or(&[][..], Vec::as_slice) {
                if !by_id.contains_key(&next) {
                    return Err(PackError::MissingDependency { path: by_id[&id].output.clone(), id: next });
                }
                if seen.insert(next) {
                    stack.push(next);
                }
            }
        }
        Ok(seen)
    };

    // The one zone that reaches each asset, or `None` once a second has. A zone's own parts are its roots
    // too: its shapes' meshes are cooked from it and reached by nothing (`zone`'s "Shapes").
    let mut owner: HashMap<AssetId, Option<AssetId>> = HashMap::new();
    for asset in &zones {
        let parts = report.assets.iter().filter(|part| part.source == asset.source).map(|part| part.id);
        for id in walk(parts.collect())? {
            owner.entry(id).and_modify(|owner| *owner = None).or_insert(Some(asset.id));
        }
    }
    let shared = walk(
        report
            .assets
            .iter()
            .map(|asset| asset.id)
            .filter(|id| owner.get(id).is_none_or(Option::is_none))
            .collect(),
    )?;
    for asset in &report.assets {
        let name = match owner.get(&asset.id).copied().flatten() {
            Some(zone) if !shared.contains(&asset.id) => packs[&zone].clone(),
            _ => home(asset),
        };
        groups.entry(name).or_default().push(asset);
    }
    Ok(groups)
}

/// The voice pack of each asset one language's lines alone reach (see the [module docs](self)): the lines,
/// their cues and their sounds, in `vo_<locale>` ([`voice::pack_name`]). What two languages' lines reach
/// isn't here, and goes in [`AUDIO`] with the rest of the sound.
fn voice_packs(report: &CookReport, cache: Option<&Cache>) -> Result<HashMap<AssetId, String>, PackError> {
    let by_id: HashMap<AssetId, &CookedAsset> = report.assets.iter().map(|asset| (asset.id, asset)).collect();
    // `None` once a second language's lines reach it.
    let mut packs: HashMap<AssetId, Option<String>> = HashMap::new();
    for asset in report.assets.iter().filter(|asset| kind(&asset.output) == Some(AssetKind::VoiceLines)) {
        let bytes = cooked_bytes(asset)?;
        let lines = VoiceLines::read(&bytes)
            .map_err(|source| PackError::Invalid { path: asset.output.clone(), source: source.into() })?;
        let pack = voice::pack_name(lines.locale.as_str());
        let mut reached = vec![asset.id];
        for cue in reach_of(asset, AssetKind::VoiceLines, cache)? {
            reached.push(cue);
            if let Some(cue) = by_id.get(&cue).filter(|cue| kind(&cue.output) == Some(AssetKind::Cue)) {
                reached.extend(reach_of(cue, AssetKind::Cue, cache)?);
            }
        }
        for id in reached {
            packs
                .entry(id)
                .and_modify(|held| {
                    if held.as_deref() != Some(pack.as_str()) {
                        *held = None;
                    }
                })
                .or_insert_with(|| Some(pack.clone()));
        }
    }
    if packs.is_empty() {
        return Ok(HashMap::new());
    }
    // Zones name cues directly, outside their load dependencies so a game can omit audio.
    // Their IDs must resolve in any language, just like a score's stingers.
    const ZONE_CUES: Stage = Stage { name: "zone cues", version: 1 };
    for asset in report.assets.iter().filter(|asset| kind(&asset.output) == Some(AssetKind::Zone)) {
        let cues = cached_ids(asset, ZONE_CUES, cache, |bytes| {
            Ok(sapphire_zone::Zone::read(bytes)?.presentation.sounds.to_native().cues())
        })?;
        for cue in cues {
            packs.insert(cue, None);
        }
    }
    // Scores require their stems and stinger cues. Only after every score has claimed its
    // cues do we know which cues' sounds must also stay in audio, regardless of source order.
    for of in [AssetKind::Score, AssetKind::Cue] {
        for asset in report.assets.iter().filter(|asset| kind(&asset.output) == Some(of)) {
            if packs.get(&asset.id).is_some_and(Option::is_some) {
                continue;
            }
            for dependency in reach_of(asset, of, cache)? {
                packs.insert(dependency, None);
            }
        }
    }
    Ok(packs.into_iter().filter_map(|(id, pack)| Some((id, pack?))).collect())
}

/// What cooked `asset`, of kind `of`, reaches, from the cache if its bytes have been asked before.
fn reach_of(asset: &CookedAsset, of: AssetKind, cache: Option<&Cache>) -> Result<Vec<AssetId>, PackError> {
    cached_ids(asset, REACH, cache, |bytes| of.reach(bytes))
}

/// The IDs a particular reader extracts from a cooked asset, keyed separately by reader.
fn cached_ids(
    asset: &CookedAsset,
    reader: Stage,
    cache: Option<&Cache>,
    read: impl FnOnce(&[u8]) -> Result<Vec<AssetId>, AssetError>,
) -> Result<Vec<AssetId>, PackError> {
    let key = CacheKey::reach(&asset.output_hash, reader);
    if let Some(cache) = cache
        && let Some(cached) = cache.get(&key)?
        && let Ok(reach) = postcard::from_bytes(&cached)
    {
        return Ok(reach);
    }
    let path = &asset.output;
    let bytes = cooked_bytes(asset)?;
    let reach = read(&bytes).map_err(|source| PackError::Invalid { path: path.clone(), source })?;
    if let Some(cache) = cache {
        cache.put(&key, &postcard::to_allocvec(&reach).expect("asset IDs always encode"))?;
    }
    Ok(reach)
}

/// What each mesh and variant of `report` draws through ([`pipeline_keys_of`]), by ID, from what each reaches,
/// `read` ([`reaches`]): one entry of the cache for the whole cook ([`CacheKey::table`], M6 C11c), keyed by
/// each one's bytes, kind and its references' bytes in order, as each one's own entry is, and made from those
/// where it's missing.
fn pipeline_keys<'a>(
    report: impl IntoIterator<Item = &'a CookedAsset>,
    read: &HashMap<AssetId, Vec<AssetId>>,
    assets: &HashMap<AssetId, &CookedAsset>,
    cache: Option<&Cache>,
) -> Result<HashMap<AssetId, Vec<PipelineKey>>, PackError> {
    let mut drawn = Vec::new();
    for asset in report {
        let Some(of) = kind(&asset.output).filter(|of| of.has_pipeline_keys()) else { continue };
        let missing = |id| PackError::MissingDependency { path: asset.output.clone(), id };
        let references = (read[&asset.id].iter())
            .map(|id| assets.get(id).copied().ok_or_else(|| missing(*id)))
            .collect::<Result<Vec<_>, _>>()?;
        drawn.push((asset, of, references));
    }
    let rows: Vec<([u8; blake3::OUT_LEN], usize, Vec<[u8; blake3::OUT_LEN]>)> = (drawn.iter())
        .map(|(asset, of, references)| {
            let hashes = references.iter().map(|reference| *reference.output_hash.as_bytes()).collect();
            (*asset.output_hash.as_bytes(), of.index(), hashes)
        })
        .collect();
    let key = CacheKey::table("pipeline keys", PIPELINE_KEYS, &rows);
    let kept = match cache {
        Some(cache) => cache.get(&key)?.and_then(|bytes| postcard::from_bytes::<Vec<Vec<u8>>>(&bytes).ok()),
        None => None,
    };
    let kept = kept.filter(|kept| kept.len() == drawn.len()).and_then(|kept| {
        kept.iter().map(|rows| keys_of_rows(rows)).collect::<Option<Vec<Vec<PipelineKey>>>>()
    });
    let keys = match kept {
        Some(keys) => keys,
        None => {
            let keys = (drawn.iter())
                .map(|(asset, of, references)| {
                    pipeline_keys_of(asset, *of, references.clone(), assets, cache)
                })
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(cache) = cache {
                let rows: Vec<Vec<u8>> = keys.iter().map(|keys| rows_of_keys(keys)).collect();
                cache.put(&key, &postcard::to_allocvec(&rows).expect("bytes always encode"))?;
            }
            keys
        }
    };
    Ok(drawn.iter().map(|(asset, ..)| asset.id).zip(keys).collect())
}

/// What mesh `asset` draws through ([`PipelineKey::of_mesh`]), or what variant `asset` adds to its base's
/// ([`PipelineKey::of_variant`], M6 W19), from the cache if its bytes and those of what it references have been
/// asked before. Its materials may be in any pack, so `assets` is the whole cook's.
fn pipeline_keys_of(
    asset: &CookedAsset,
    of: AssetKind,
    references: Vec<&CookedAsset>,
    assets: &HashMap<AssetId, &CookedAsset>,
    cache: Option<&Cache>,
) -> Result<Vec<PipelineKey>, PackError> {
    let path = &asset.output;
    let missing = |id| PackError::MissingDependency { path: path.clone(), id };
    let hashes: Vec<_> = references.iter().map(|reference| *reference.output_hash.as_bytes()).collect();
    let key = CacheKey::pipeline_keys(&asset.output_hash, &hashes, PIPELINE_KEYS);
    if let Some(cache) = cache
        && let Some(cached) = cache.get(&key)?
        && let Some(keys) = keys_of_rows(&cached)
    {
        return Ok(keys);
    }
    let mut materials: HashMap<AssetId, SlotMaterial> = HashMap::new();
    for reference in references {
        if kind(&reference.output) == Some(AssetKind::Material) {
            let bytes = cooked_bytes(reference)?;
            let material = Material::read(&bytes).map_err(|source| PackError::Invalid {
                path: reference.output.clone(),
                source: source.into(),
            })?;
            materials.insert(reference.id, (material.family, material.flags(), material.reads_reflection()));
        }
    }
    let bytes = cooked_bytes(asset)?;
    let invalid = |path: &PathBuf, source: AssetError| PackError::Invalid { path: path.clone(), source };
    let keys = if of == AssetKind::Variant {
        let variant = Variant::read(&bytes).map_err(|source| invalid(path, source.into()))?;
        let base = assets.get(&variant.base).copied().ok_or_else(|| missing(variant.base))?;
        let base_bytes = cooked_bytes(base)?;
        let mesh = Mesh::read(&base_bytes).map_err(|source| invalid(&base.output, source.into()))?;
        PipelineKey::of_variant(variant, mesh, |id| materials.get(&id).copied()).map_err(missing)?
    } else {
        let mesh = Mesh::read(&bytes).map_err(|source| invalid(path, source.into()))?;
        PipelineKey::of_mesh(mesh, |id| materials.get(&id).copied()).map_err(missing)?
    };
    if let Some(cache) = cache {
        cache.put(&key, &rows_of_keys(&keys))?;
    }
    Ok(keys)
}

/// The rows a pack's table stores `keys` as.
fn rows_of_keys(keys: &[PipelineKey]) -> Vec<u8> {
    keys.iter().flat_map(|key| key.to_row()).collect()
}

/// The keys of `rows`, or `None` if they aren't rows of keys.
fn keys_of_rows(rows: &[u8]) -> Option<Vec<PipelineKey>> {
    let (rows, rest) = rows.as_chunks::<{ PipelineKey::ROW_LEN }>();
    let keys = rows.iter().map(|row| PipelineKey::from_row(row).ok());
    if rest.is_empty() { keys.collect() } else { None }
}

/// The bytes of cooked `asset`, aligned as cooked files are read, if they're still what its cook wrote.
fn cooked_bytes(asset: &CookedAsset) -> Result<AlignedVec<16>, PackError> {
    let path = &asset.output;
    let read_error = |source| PackError::Read { path: path.clone(), source };
    let mut bytes = AlignedVec::<16>::new();
    bytes.extend_from_reader(&mut fs::File::open(path).map_err(read_error)?).map_err(read_error)?;
    if blake3::hash(&bytes) != asset.output_hash {
        return Err(PackError::Changed { path: path.clone() });
    }
    Ok(bytes)
}

/// An asset of a pack, with its kind, codec and packed key, and for a mesh what it draws through.
struct Packing<'a> {
    asset: &'a CookedAsset,
    kind: AssetKind,
    codec: Codec,
    key: CacheKey,
    pipeline_keys: Vec<PipelineKey>,
}

/// Whether a kind's assets carry their names into a pack: those a person asks for by name, so the tools can
/// find them with no list in code. The rest stay IDs (rule R5).
fn carries_a_name(kind: AssetKind) -> bool {
    matches!(kind, AssetKind::Clip | AssetKind::MoveSet | AssetKind::Enemy | AssetKind::Playable)
}

/// Two move sets with one name can't be told apart by what follows a document's edits by its file's name.
fn check_move_set_names(report: &CookReport) -> Result<(), PackError> {
    let mut seen: HashMap<&str, &Path> = HashMap::new();
    for asset in report.assets.iter().filter(|asset| kind(&asset.output) == Some(AssetKind::MoveSet)) {
        if let Some(first) = seen.insert(&asset.name, &asset.source) {
            return Err(PackError::MoveSetNameClash {
                first: first.to_owned(),
                second: asset.source.clone(),
            });
        }
    }
    Ok(())
}

/// Stage only changed parts, on disk. A later encoding or layout refusal leaves every
/// previously published pack in place. Each rename still publishes one file at a time.
struct Batch {
    cap: u64,
    compact: bool,
    pending: Vec<(PathBuf, PathBuf, blake3::Hash)>,
}

impl Batch {
    fn new(cap: u64, compact: bool) -> Self {
        Self { cap, compact, pending: Vec::new() }
    }

    fn stage(&mut self, path: &Path, bytes: &[u8], hash: blake3::Hash) -> Result<(), CookError> {
        use std::io::Write as _;

        let error = |source| CookError::Write { path: path.to_owned(), source };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(error)?;
        }
        let (staged, mut file) = crate::meta::staged_file(path).map_err(error)?;
        self.pending.push((staged, path.to_owned(), hash));
        file.write_all(bytes).map_err(error)
    }

    fn publish(self, cache: Option<&Cache>) -> Result<(), CookError> {
        for (staged, path, hash) in &self.pending {
            let error = |source| CookError::Write { path: path.clone(), source };
            fs::rename(staged, path).map_err(error)?;
            if let Some(cache) = cache {
                cache.stats().wrote(path, *hash).map_err(error)?;
            }
        }
        Ok(())
    }
}

impl Drop for Batch {
    fn drop(&mut self) {
        for (staged, _, _) in &self.pending {
            let _ = fs::remove_file(staged);
        }
    }
}

/// Brings pack `name`, holding `assets`, up to date, in parts of at most `cap` bytes: one [`PackedPack`] a part.
#[expect(
    clippy::too_many_arguments,
    reason = "a pack, what it holds, what that draws through, and where it goes"
)]
fn pack_group(
    name: &str,
    assets: &[&CookedAsset],
    ids: &HashMap<AssetId, &CookedAsset>,
    pipeline_keys: &HashMap<AssetId, Vec<PipelineKey>>,
    out: &Path,
    cache: Option<&Cache>,
    workers: usize,
    batch: &mut Batch,
) -> Result<Vec<PackedPack>, PackError> {
    let cap = batch.cap;
    if name.contains('.') {
        return Err(PackError::PackName { name: name.to_owned() });
    }
    let path = |part| out.join(format::file_name(&format::part_name(name, part)));
    let mut packing = assets
        .iter()
        .map(|&asset| {
            let kind =
                kind(&asset.output).ok_or_else(|| PackError::UnknownKind { path: asset.output.clone() })?;
            let codec = codec(kind);
            let pipeline_keys = pipeline_keys.get(&asset.id).cloned().unwrap_or_default();
            Ok(Packing {
                asset,
                kind,
                codec,
                key: CacheKey::packed(&asset.output_hash, kind, PACKER, codec, ZSTD_LEVEL),
                pipeline_keys,
            })
        })
        .collect::<Result<Vec<_>, PackError>>()?;
    packing.sort_by_key(|packing| packing.asset.id);
    let kept_nowhere = StatCache::none();
    let files = cache.map_or(&kept_nowhere, |cache| cache.stats());
    check_unchanged(&packing, workers, files)?;
    let keys: Vec<(AssetId, CacheKey)> =
        packing.iter().map(|packing| (packing.asset.id, packing.key)).collect();
    let rows: Vec<u8> = packing.iter().flat_map(|item| rows_of_keys(&item.pipeline_keys)).collect();
    let names: Vec<(AssetId, &str)> = packing
        .iter()
        .filter(|packing| carries_a_name(packing.kind))
        .map(|packing| (packing.asset.id, packing.asset.name.as_str()))
        .collect();
    // The cap decides the cut, so it's in the key, which records each part's file hash and asset count.
    let policy = if batch.compact { "compact" } else { "normal" };
    let pack_key =
        CacheKey::pack(PACKER, &format!("{name} in {policy} parts of {cap}"), &keys, &rows, &names);
    if let Some(cache) = cache
        && let Some(recorded) = cache.get(&pack_key)?
        && let Some(packed) = up_to_date(&recorded, path, files)?
    {
        return Ok(packed
            .into_iter()
            .enumerate()
            .map(|(part, (assets, bytes))| PackedPack {
                name: format::part_name(name, part as u32),
                path: path(part as u32),
                assets,
                bytes,
                encoded: 0,
                status: PackStatus::UpToDate,
            })
            .collect());
    }

    // A cache miss for duplicated content must encode once, just as the serial cache did.
    // The first asset in ID order supplies the cached value; each occurrence gets its own ID.
    let mut by_key = HashMap::new();
    let mut jobs = Vec::new();
    let mut job_for_asset = Vec::with_capacity(packing.len());
    let mut remaining = Vec::new();
    for (index, item) in packing.iter().enumerate() {
        let job = cache.and_then(|_| by_key.get(&item.key).copied()).unwrap_or_else(|| {
            let job = jobs.len();
            jobs.push(index);
            remaining.push(0usize);
            by_key.insert(item.key, job);
            job
        });
        job_for_asset.push(job);
        remaining[job] += 1;
    }
    let mut results = encode_jobs(&packing, &jobs, cache, workers);
    let mut encoded = Vec::with_capacity(packing.len());
    let mut packed = Vec::with_capacity(packing.len());
    for (index, item) in packing.iter().enumerate() {
        let asset = item.asset;
        let job = job_for_asset[index];
        remaining[job] -= 1;
        let (mut pack_asset, fresh) = if remaining[job] == 0 {
            results[job].take().expect("every encoding job finished")?
        } else {
            match results[job].as_ref().expect("shared encoding remains until its last asset") {
                Ok((asset, fresh)) => (asset.clone(), *fresh),
                Err(_) => return Err(results[job].take().expect("the failed job is present").unwrap_err()),
            }
        };
        encoded.push(fresh && jobs[job] == index);
        // Identical cooks share an encoding; each asset keeps its own ID, and what it draws through,
        // which its materials say rather than its bytes.
        pack_asset.id = asset.id;
        pack_asset.pipeline_keys.clone_from(&item.pipeline_keys);
        pack_asset.name = carries_a_name(item.kind).then(|| asset.name.clone());
        if let Some(&missing) = pack_asset.dependencies.iter().find(|id| !ids.contains_key(*id)) {
            return Err(PackError::MissingDependency { path: asset.output.clone(), id: missing });
        }
        packed.push(Some(pack_asset));
    }

    let Cut { parts: cut, stamp } = cut_for(packed.iter().flatten(), cap, batch.compact)
        .map_err(|source| PackError::Format { path: path(0), source })?;
    let parts = cut.len() as u32;
    let last = format::part_name(name, parts - 1);
    if last.len() > manifest::MAX_NAME_LEN {
        return Err(PackError::PartName { name: last });
    }
    let mut written = Vec::with_capacity(cut.len());
    let mut record = Vec::with_capacity(cut.len() * RECORD_LEN);
    for (part, members) in (0..parts).zip(cut) {
        let path = path(part);
        let fresh = members.iter().filter(|&&index| encoded[index]).count();
        let assets: Vec<PackAsset> =
            members.iter().map(|&index| packed[index].take().expect("each asset is in one part")).collect();
        let count = assets.len();
        let bytes = format::write_part(assets, part, parts, stamp)
            .map_err(|source| PackError::Format { path: path.clone(), source })?;
        let hash = blake3::hash(&bytes);
        if file_hash(&path, files)?.map(|(hash, _)| hash) != Some(hash) {
            batch.stage(&path, &bytes, hash)?;
        }
        record.extend_from_slice(hash.as_bytes());
        record.extend_from_slice(&(count as u32).to_le_bytes());
        written.push(PackedPack {
            name: format::part_name(name, part),
            path,
            assets: count,
            bytes: bytes.len() as u64,
            encoded: fresh,
            status: PackStatus::Packed,
        });
    }
    if let Some(cache) = cache {
        cache.put(&pack_key, &record)?;
    }
    Ok(written)
}

/// Bytes a pack's record in the cache gives each part: its file's hash and its asset count.
const RECORD_LEN: usize = 36;

/// Each part's asset count and file length, if `record` says what the part files `path` names hold now.
fn up_to_date(
    record: &[u8],
    path: impl Fn(u32) -> PathBuf,
    files: &StatCache,
) -> Result<Option<Vec<(usize, u64)>>, PackError> {
    let (parts, rest) = record.as_chunks::<RECORD_LEN>();
    if parts.is_empty() || !rest.is_empty() {
        return Ok(None);
    }
    let mut found = Vec::with_capacity(parts.len());
    for (part, recorded) in (0u32..).zip(parts) {
        match file_hash(&path(part), files)? {
            Some((hash, len)) if hash.as_bytes()[..] == recorded[..32] => {
                let assets = u32::from_le_bytes(*recorded[32..].first_chunk().expect("4 bytes"));
                found.push((assets as usize, len));
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(found))
}

/// A pack's cut: each part's assets, by their place in what was cut, and the stamp every part's header carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub parts: Vec<Vec<usize>>,
    /// The cut's shape (its bucket count and the units alone), the same for every cut that puts each asset in
    /// the same part; zeros for a pack of one part.
    pub stamp: [u8; 8],
}

/// How a pack of `assets` is cut into parts whose files hold at most `cap` bytes (see "Parts" in the
/// [module docs](self)): one part if they fit. A texture goes with its levels, a unit. A unit too large for a
/// part with others is a part alone, after the rest, which are cut by the first bits of their units' hashed
/// IDs into the fewest buckets, a power of two, that each fit; a bucket that holds nothing is an empty part, so
/// the count and the numbering hold while the bucket count does. A tool that lays a cooked pack out again (a
/// patch's rehearsal) cuts it the same way.
pub fn cut<'a>(assets: impl Iterator<Item = &'a PackAsset>, cap: u64) -> Result<Cut, format::PackError> {
    cut_for(assets, cap, false)
}

/// A compact retry minimizes the total file count instead of minimizing the
/// number of units moved out of buckets.
fn cut_for<'a>(
    assets: impl Iterator<Item = &'a PackAsset>,
    cap: u64,
    compact: bool,
) -> Result<Cut, format::PackError> {
    let assets: Vec<&PackAsset> = assets.collect();
    let room = cap.saturating_sub(format::PACK_OVERHEAD);
    let total: u64 = assets.iter().map(|asset| asset.packed_len()).sum();
    if total <= room {
        return Ok(Cut { parts: vec![(0..assets.len()).collect()], stamp: [0; 8] });
    }
    // Each asset's unit, by the place of the asset that leads it: a texture leads its levels.
    let places: HashMap<AssetId, usize> =
        assets.iter().enumerate().map(|(index, asset)| (asset.id, index)).collect();
    let mut unit: Vec<usize> = (0..assets.len()).collect();
    for (index, asset) in assets.iter().enumerate().filter(|(_, asset)| asset.kind == AssetKind::Texture) {
        for level in 0..texture_level::MAX_LEVELS {
            match places.get(&TextureLevel::id(asset.id, level)) {
                Some(&at) if assets[at].kind == AssetKind::TextureLevel => unit[at] = index,
                _ => break,
            }
        }
    }
    let mut units: BTreeMap<usize, (u64, Vec<usize>)> = BTreeMap::new();
    for (index, &lead) in unit.iter().enumerate() {
        let entry = units.entry(lead).or_default();
        entry.0 += assets[index].packed_len();
        entry.1.push(index);
    }
    let hashed = |lead: usize| {
        let hash = blake3::hash(&assets[lead].id.to_bytes());
        u64::from_be_bytes(*hash.as_bytes().first_chunk().expect("8 bytes"))
    };
    // Try every legal prefix length. Keeping the smallest units first puts the fewest
    // units alone for a given bucket count. The ID tie break is independent of input order.
    let mut units: Vec<_> = units
        .into_iter()
        .map(|(lead, (len, members))| (len, assets[lead].id, hashed(lead), members))
        .collect();
    units.sort_unstable_by_key(|&(len, id, _, _)| (len, id));
    let limit = manifest::MAX_PACKS.min(format::MAX_PARTS as usize);
    let buckets = |bits| {
        let mut free = vec![room; 1usize << bits];
        units.iter().map(move |&(len, _, hash, _)| {
            let index = bucket(hash, bits);
            free[index] = free[index].checked_sub(len)?;
            Some(index)
        })
    };
    let count = |bits| if units[0].0 > room { 0 } else { 1usize << bits };
    let bits = (0..=limit.ilog2())
        .filter_map(|bits| {
            let private = buckets(bits).filter(Option::is_none).count();
            let files = private + count(bits);
            let priority = if compact { (files, private) } else { (private, files) };
            (files <= limit).then_some((priority, bits))
        })
        .min()
        .ok_or(format::PackError::Uncuttable { cap })?
        .1;
    let mut parts = vec![Vec::new(); count(bits)];
    let mut alone = Vec::new();
    let destinations: Vec<_> = buckets(bits).collect();
    for ((_, id, _, members), index) in units.into_iter().zip(destinations) {
        match index {
            Some(index) => parts[index].extend(members),
            None => alone.push((id, members)),
        }
    }
    alone.sort_unstable_by_key(|&(id, _)| id);
    // The shape: which bucket each unit goes in follows from the bucket count, so a part of one cut and a part
    // of another with the same shape never hold an asset twice or lose one between them.
    let mut shape = blake3::Hasher::new();
    shape.update(b"sapphire pack cut");
    shape.update(&(parts.len() as u32).to_le_bytes());
    for (id, members) in alone {
        shape.update(&id.to_bytes());
        parts.push(members);
    }
    for members in &mut parts {
        members.sort_unstable();
    }
    shape.update(&(parts.len() as u32).to_le_bytes());
    // A single oversized unit also writes the ordinary one-part header.
    let stamp =
        if parts.len() == 1 { [0; 8] } else { *shape.finalize().as_bytes().first_chunk().expect("8 bytes") };
    Ok(Cut { parts, stamp })
}

/// The bucket of `bits` bits a unit whose ID hashes to `hash` goes in: its hash's first bits.
fn bucket(hash: u64, bits: u32) -> usize {
    if bits == 0 { 0 } else { (hash >> (64 - bits)) as usize }
}

/// An encoding and whether this run compressed it rather than reading its cache entry.
type Encoded = Result<(PackAsset, bool), PackError>;

/// Complete each independent encoding, retaining stable result order despite varied asset sizes.
fn encode_jobs(
    packing: &[Packing<'_>],
    jobs: &[usize],
    cache: Option<&Cache>,
    workers: usize,
) -> Vec<Option<Encoded>> {
    let encode_job = |job: usize, workers| {
        let Packing { asset, kind, codec, key, .. } = &packing[jobs[job]];
        if let Some(cache) = cache
            && let Some(cached) = cache.get(key)?
            && let Ok(packed) = postcard::from_bytes::<PackAsset>(&cached)
        {
            return Ok((packed, false));
        }
        let packed = encode(asset, *kind, *codec, workers)?;
        if let Some(cache) = cache {
            cache.put(key, &postcard::to_allocvec(&packed).expect("pack assets always encode"))?;
        }
        Ok((packed, true))
    };
    encode_jobs_with(packing, jobs, workers, encode_job)
}

/// Keeps job-indexed results even when the size-based schedule completes in another order.
fn encode_jobs_with(
    packing: &[Packing<'_>],
    jobs: &[usize],
    workers: usize,
    encode_job: impl Fn(usize, usize) -> Encoded + Sync,
) -> Vec<Option<Encoded>> {
    let workers = workers.max(1);
    if workers == 1 || jobs.len() <= 1 {
        return (0..jobs.len()).map(|job| Some(encode_job(job, workers))).collect();
    }
    // A zone's reflection probes can dwarf everything else in its pack. Give each zstd job
    // of at least 1 MiB and over 1.5 times a worker's share of all job bytes the budget first.
    // Smaller jobs can keep the workers busy in parallel without splitting their blocks.
    // Metadata is a hint only: encode reads the file and reports errors in ID order.
    let sizes: Vec<_> = jobs
        .iter()
        .map(|&index| fs::metadata(&packing[index].asset.output).map_or(0, |meta| meta.len()))
        .collect();
    let share = sizes.iter().copied().fold(0u64, u64::saturating_add) / workers as u64;
    let mut results: Vec<_> = (0..jobs.len()).map(|_| None).collect();
    let mut schedule = Vec::with_capacity(jobs.len());
    for (job, size) in sizes.into_iter().enumerate() {
        if size > share + share / 2 && size >= 1 << 20 && packing[jobs[job]].codec == Codec::Zstd {
            results[job] = Some(encode_job(job, workers));
        } else {
            schedule.push((std::cmp::Reverse(size), job));
        }
    }
    schedule.sort_unstable();
    let next = AtomicUsize::new(0);
    let batches = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.min(schedule.len()))
            .map(|_| {
                scope.spawn(|| {
                    let mut completed = Vec::new();
                    while let Some(&(_, job)) = schedule.get(next.fetch_add(1, Ordering::Relaxed)) {
                        completed.push((job, encode_job(job, 1)));
                    }
                    completed
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("pack encoding worker panicked"))
            .collect::<Vec<_>>()
    });
    for batch in batches {
        for (job, result) in batch {
            results[job] = Some(result);
        }
    }
    results
}

/// The blake3 hash and length of the pack file at `path`, by its stat through `files` where that stands, or
/// `None` if there is none.
fn file_hash(path: &Path, files: &StatCache) -> Result<Option<(blake3::Hash, u64)>, PackError> {
    let read_error = |source| PackError::Read { path: path.to_owned(), source };
    let Some(hash) = files.hash(path, Role::Output).map_err(read_error)? else { return Ok(None) };
    let len = fs::metadata(path).map_err(read_error)?.len();
    Ok(Some((hash, len)))
}

/// Refuses cooked files that aren't what their cook wrote, naming the first in asset order (see the
/// [module docs](self)). On every worker, since an unchanged pack spends more time here than anywhere.
fn check_unchanged(packing: &[Packing<'_>], workers: usize, files: &StatCache) -> Result<(), PackError> {
    let unchanged = |asset: &CookedAsset| {
        let path = &asset.output;
        let read_error = |source| PackError::Read { path: path.clone(), source };
        let hash = files.hash(path, Role::Output).map_err(read_error)?;
        let hash = hash.ok_or_else(|| read_error(io::ErrorKind::NotFound.into()))?;
        if hash == asset.output_hash { Ok(()) } else { Err(PackError::Changed { path: path.clone() }) }
    };
    let next = AtomicUsize::new(0);
    let failures: Vec<(AssetId, PackError)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.max(1))
            .map(|_| {
                scope.spawn(|| {
                    let mut failures = Vec::new();
                    while let Some(item) = packing.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if let Err(error) = unchanged(item.asset) {
                            failures.push((item.asset.id, error));
                        }
                    }
                    failures
                })
            })
            .collect();
        handles.into_iter().flat_map(|handle| handle.join().expect("a freshness check panicked")).collect()
    });
    failures.into_iter().min_by_key(|(id, _)| *id).map_or(Ok(()), |(_, error)| Err(error))
}

/// The bytes of a cooked asset, as its cook wrote them.
fn read_cooked(asset: &CookedAsset) -> Result<AlignedVec<16>, PackError> {
    let path = &asset.output;
    let read_error = |source| PackError::Read { path: path.clone(), source };
    let mut file = fs::File::open(path).map_err(read_error)?;
    let mut bytes = AlignedVec::<16>::new();
    bytes.extend_from_reader(&mut file).map_err(read_error)?;
    if blake3::hash(&bytes) != asset.output_hash {
        return Err(PackError::Changed { path: path.clone() });
    }
    Ok(bytes)
}

/// Reads a cooked asset, checks it as the runtime will, and encodes it.
fn encode(
    asset: &CookedAsset,
    kind: AssetKind,
    codec: Codec,
    workers: usize,
) -> Result<PackAsset, PackError> {
    let path = &asset.output;
    let bytes = read_cooked(asset)?;
    let dependencies =
        kind.references(&bytes).map_err(|source| PackError::Invalid { path: path.clone(), source })?;
    PackAsset::encode_on(asset.id, kind, codec, &bytes, dependencies, ZSTD_LEVEL, workers)
        .map_err(|source| PackError::Format { path: path.clone(), source })
}

#[cfg(test)]
mod tests;
