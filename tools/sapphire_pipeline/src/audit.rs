//! The cook audit (M6 K1): a report every cook writes beside its cooked files, `cook_audit.ron`, saying
//! what the cooked representation holds and what it could fold or drop, with no change to any cooked byte.
//! It decides how deep character levels can go (M6 K3), which control maps can fold into their materials
//! (K4) and whether an alpha-tested coverage cook is worth making.
//!
//! - **Maps:** each texture's cooked bytes, tail and levels together, and the sum by texture class.
//! - **Materials:** the census of alpha modes by family, with the alpha-tested and blended ones named; and
//!   for each anime character material, which channels of its control map and layer mask are constant,
//!   constant per region (one value a material ID, the region the control map's alpha picks) or vary
//!   within a region (a gradient or painted detail), with each region's range.
//! - **Meshes:** each cooked level's triangles, vertices and error; for a mesh cooked from a mesh source,
//!   the share of LOD0's vertices the simplifier locks by cause and the chain built again with nothing
//!   locked at the same targets and error budgets ([`optimize::audit_chain`], a dry run); and for each
//!   material slot whose material has a control map, how many triangles disagree with it: a triangle
//!   disagrees where its vertices' region ID ([`VertexFlags::MATERIAL_ID_MASK`]) differs among them or from
//!   the control map's ID at any texel whose centre it covers in UV space; and, whatever its vertices hold,
//!   how many straddle regions, covering texels of more than one ID (the triangles no vertex ID could
//!   stand in for the map at). A mesh without a `_MATERIAL_ID` attribute holds ID 0 everywhere. A slot whose
//!   UVs span more than [`MAX_WRAPS`] of its map's repeats on either axis tiles rather than drawing regions,
//!   so its triangles aren't held to the map: its record names the map and says `None` for both counts,
//!   and the report lists it with its span ([`CookAudit::tiling`], written only when a slot tiles), as the
//!   cook prints it, so that one stray UV taking a slot out of region agreement shows.
//!
//! The audit builds the chain the cook builds, on its own copy of the cook's path to LOD0 (import, outline
//! normals, the foliage bake), and refuses a mesh whose cooked levels aren't that chain's, after the mobile
//! cook's skip, by each level's triangles, the vertices they use and its error to the bit (both paths run the
//! same simplifier on the same LOD0 and scale its errors alike). A step added to one path and not the other
//! fails the audit by name rather than leaving it describing a chain no cook made.
//!
//! Maps are read as their sources generate them (a map document's image, a texture's decoded source), at
//! full size, before a cook's size cap or block compression. Region agreement is read on the imported
//! mesh before a merge group (M5 L15) folds its slots, so it is each authored slot's. A zone's cells report
//! their levels alone.
//!
//! **Determinism:** the report names sources and outputs relative to the cook's roots, sorts every list
//! and map, and holds no time, so a second cook writes it byte for byte. Each mesh's and material's part
//! is kept in the content cache under its asset's cook key ([`CacheKey::audit`]) and the whole report
//! under a key over every asset's, so a cook that changed nothing reads one entry.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread;

use bevy_reflect::TypePath;
use sapphire_assets::material::{
    AnimeCharacterMaterial, AnyMaterialDocument, CharacterSurface, Material, MaterialFamily, MaterialFlags,
};
use sapphire_assets::mesh::{Mesh, VertexFlags};
use sapphire_assets::texture::Swizzle;
use sapphire_assets::{AssetId, AssetKind};
use sapphire_reflect::{Decoder, VersionError, Versioned};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::cache::{Cache, CacheError, CacheKey, Stage};
use crate::cook::{self, Cook, CookError, CookReport, CookedAsset};
use crate::import::image::SourceImage;
use crate::material;
use crate::material::fold::{self, Kept, RegionIds};
use crate::merge;
use crate::mesh::ImportedMesh;
use crate::meta::{ImportSettings, SourceAsset};
use crate::optimize::{self, ChainAudit};
use crate::sources::{HeldSource, Sources};
use crate::{bake, bake::foliage};

/// The report's file name, beside a cook's cooked files.
pub const FILE_NAME: &str = "cook_audit.ron";

/// The audit, as cache keys know it. Bump the version whenever what it reports changes for the same cook.
/// 5: a member of a merge group on the cook folds where its group does, held to the regions of the group's
/// material, which it draws with (M6 K4). 4: a folded slot held to the regions the shader picks, an ID past the material's last region its last, the
/// vertices' and the map's alike (`unfolding`, M6 K4). 3: each anime character material's and merge group's
/// control fold, and a mesh slot that binds a folded material refused unless its triangles agree with the map
/// (M6 K4). 2: a slot tiling past [`MAX_WRAPS`]
/// isn't held to its control map, and the report lists it with its span ([`CookAudit::tiling`]); the whole
/// report is kept as its text (M6 backfill).
/// 6: shared meshes fold the owner's skeleton cut before rebuilding their levels.
/// 7: hold variant material overrides to their destination slots too.
/// 8: sample control regions at layer texel centres.
pub const AUDITOR: Stage = Stage { name: "audit", version: 8 };

/// How many of its control map's repeats a slot's UVs may span on either axis for its triangles to be held
/// to the map's regions. Character UVs lie within one; past this the slot tiles, and testing each texel
/// centre a triangle's box covers would grow with the square of the span.
pub const MAX_WRAPS: f32 = 2.0;

/// Meshes and materials audited at once, at most: as many as a cook's workers.
const WORKERS: usize = 4;

/// What a cook holds, as `cook_audit.ron` says it: see the [module docs](self).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::pipeline"]
#[serde(deny_unknown_fields)]
pub struct CookAudit {
    /// `desktop` or `mobile`.
    pub cook: String,
    /// Cooked texture bytes by class (`color`, `normal`, `mask`, `ramp`, `ILM`, `SDF`, `HDR`).
    pub textures: BTreeMap<String, ClassBytes>,
    pub alpha: AlphaCensus,
    /// Every texture, by source then output.
    pub maps: Vec<MapBytes>,
    /// Every material document, by source.
    pub materials: Vec<MaterialAudit>,
    /// Every cooked mesh, by source then output.
    pub meshes: Vec<MeshAudit>,
    /// Every slot with a control map whose UVs span more than [`MAX_WRAPS`] of its repeats, and so isn't
    /// held to it, by source then slot: written only when there is one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tiling: Vec<TilingSlot>,
}

/// A slot that tiles its control map rather than drawing its regions: one stray UV can take a slot out of
/// region agreement, and this says which and how far.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TilingSlot {
    /// The mesh, by source.
    pub source: String,
    pub slot: String,
    /// Its UVs' span in repeats of the map, across then down.
    pub span: [f32; 2],
}

impl fmt::Display for TilingSlot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [across, down] = self.span;
        write!(f, "{}#{} spans {across:.2} x {down:.2} repeats", self.source, self.slot)
    }
}

impl Versioned for CookAudit {
    /// 2: each anime character material's control fold, and each mesh's merge groups' (M6 K4). 1: M6 K1.
    const VERSION: u32 = 2;

    fn upgrade<D: Decoder>(version: u32, _data: D) -> Result<Self, VersionError<D::Error>> {
        Err(VersionError::TooOld { found: version, oldest: Self::VERSION })
    }
}

impl CookAudit {
    /// `cook_audit.ron`'s text.
    pub fn to_ron(&self) -> Result<String, sapphire_serialize::DocumentError> {
        sapphire_serialize::to_ron(self)
    }

    /// Reads `cook_audit.ron`'s text.
    pub fn from_ron(text: &str) -> Result<Self, sapphire_serialize::DocumentError> {
        sapphire_serialize::from_ron(text)
    }
}

/// The textures of one class.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassBytes {
    pub maps: u32,
    /// Their cooked files' bytes, levels included.
    pub bytes: u64,
}

/// One texture's cooked bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapBytes {
    pub source: String,
    /// The texture's own cooked file: its tail, where it is split into levels.
    pub output: String,
    pub class: String,
    /// Its cooked files' bytes: the tail and every level above it.
    pub bytes: u64,
    /// How many level files it is split into, beside the tail.
    pub levels: u32,
}

/// Every material, a mesh's own generated ones included, by how it treats alpha, as its cooked flags say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlphaCensus {
    /// By family (`anime character`, `environment`, …).
    pub families: BTreeMap<String, AlphaCounts>,
    /// The alpha-tested ones: a material document by its source, a mesh's generated one as
    /// `<mesh source>#<slot>`. An anime character material alpha-tests for a `Mask` alpha or for a region
    /// that sees through (M5 L11).
    pub alpha_tested: Vec<String>,
    /// The blended ones, named as the alpha-tested are.
    pub blended: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AlphaCounts {
    pub opaque: u32,
    pub alpha_tested: u32,
    pub blended: u32,
}

/// One material document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialAudit {
    pub source: String,
    pub family: String,
    /// `opaque`, `alpha-tested` or `blended`, as its cooked flags say.
    pub alpha: String,
    /// An anime character material's own maps.
    pub character: Option<CharacterAudit>,
}

/// What an anime character material's maps hold.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CharacterAudit {
    /// `body`, `face`, `hair` or `eye`.
    pub surface: String,
    /// The regions its document sets parameters for.
    pub regions: u32,
    /// Regions that see through (M5 L11).
    pub see_through: u32,
    /// The control map: R highlight mask, G shadow bias, B highlight size, by the regions of its A.
    pub control: Option<MapChannels>,
    /// The layer mask (R matcap, G metallic, B emission, A stocking density), by the control map's
    /// regions where the material has one.
    pub layer_mask: Option<MapChannels>,
    /// Whether its cook folds the control map into its regions (M6 K4), and why not where it doesn't;
    /// `None` without a control map the tree makes.
    pub fold: Option<ControlFold>,
}

/// Whether a control map folds into its material (M6 K4, [`fold`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControlFold {
    /// The cooked material carries the map's values a region and leaves it unbound.
    Folded,
    /// The cooked material binds it, for this reason.
    Kept(Kept),
}

impl ControlFold {
    fn of(verdict: &Result<fold::Values, Kept>) -> Self {
        match verdict {
            Ok(_) => Self::Folded,
            Err(kept) => Self::Kept(kept.clone()),
        }
    }
}

/// A merge group's material (M5 L15), whose control map folds by its members' own (M6 K4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MergedAudit {
    pub group: String,
    pub fold: ControlFold,
}

/// One map's channels, read at its source's size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MapChannels {
    pub source: String,
    pub width: u32,
    pub height: u32,
    /// The material IDs the control map's alpha holds over this map, with how many of its texels each
    /// covers; empty when the material has no control map.
    pub regions: Vec<RegionTexels>,
    pub channels: Vec<ChannelAudit>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionTexels {
    pub id: u8,
    pub texels: u32,
}

/// One channel of a map.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelAudit {
    /// `r`, `g`, `b` or `a`.
    pub channel: String,
    pub shape: ChannelShape,
    pub min: f32,
    pub max: f32,
    /// Each region's range, by ID; empty without regions.
    pub regions: Vec<RegionRange>,
}

/// How a channel's values lie over its map, each within [`fold::SAME_VALUE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelShape {
    /// One value everywhere.
    Constant,
    /// One value in each region: what a material's per-region parameters can hold instead.
    PerRegion,
    /// Values that change within a region: a gradient or painted detail.
    Varies,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegionRange {
    pub id: u8,
    pub min: f32,
    pub max: f32,
}

/// One cooked mesh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshAudit {
    pub source: String,
    pub output: String,
    /// Its cooked levels, LOD0 first.
    pub levels: Vec<CookedLevel>,
    /// The simplifier's locks and the chain relaxed of them: meshes cooked from a mesh source alone.
    pub chain: Option<ChainAudit>,
    /// Each material slot of LOD0 as imported, by name.
    pub slots: Vec<SlotAudit>,
    /// Its merge groups on this cook whose material has a control map, by name: written only when it has
    /// one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub merged: Vec<MergedAudit>,
}

/// One cooked level.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CookedLevel {
    pub triangles: u32,
    /// The vertices its triangles use.
    pub vertices: u32,
    /// Its error as cooked, in object-space meters.
    pub error: f32,
}

/// One material slot of a mesh's LOD0, as imported.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotAudit {
    pub slot: String,
    /// The material document the sidecar binds, by source; `None` for the importer's own.
    pub material: Option<String>,
    /// The material's control map, by source.
    pub control: Option<String>,
    pub triangles: u32,
    /// Triangles whose vertices hold different region IDs.
    pub split: u32,
    /// Triangles that disagree with the control map (split ones included); `None` without one, or with
    /// `control` named where the slot's UVs span more than [`MAX_WRAPS`] repeats and so aren't held to it.
    pub disagreeing: Option<u32>,
    /// Triangles that cover the control map's texels of more than one region, whatever their vertices'
    /// IDs; `None` as `disagreeing` is.
    pub straddling: Option<u32>,
}

/// An audit that couldn't be made.
#[derive(Debug, thiserror::Error)]
pub enum AuditError {
    #[error("auditing {}", path.display())]
    Cook {
        path: PathBuf,
        #[source]
        source: Box<CookError>,
    },
    #[error("auditing {}: failed to read it", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("auditing {}: {why}", path.display())]
    Invalid { path: PathBuf, why: String },
    /// A source was saved since the cook read it, which a record of the audit would hold under the cook's key
    /// ([`crate::sources`]).
    #[error("{} changed during the cook; cook again", path.display())]
    SourceChanged { path: PathBuf },
    #[error(transparent)]
    Cache(#[from] CacheError),
    #[error("writing {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: Box<CookError>,
    },
}

/// Whether [`write()`] wrote the report or found it as it would write it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    Written,
    UpToDate,
}

/// What [`write()`] did: the report's path, whether it wrote it, and the report, which the asset index folds
/// in ([`crate::index`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Audited {
    pub path: PathBuf,
    pub written: Written,
    pub audit: CookAudit,
}

/// Audits the cook `report` describes, of the sources under `source_root` into `out_root`, and writes
/// [`FILE_NAME`] into `out_root` unless it already holds those bytes. With a `cache`, each mesh's and
/// material's audit is kept there, and so is the whole report.
pub fn write(
    source_root: &Path,
    out_root: &Path,
    cook: Cook,
    cache: Option<&Path>,
    report: &CookReport,
) -> Result<Audited, AuditError> {
    let cache = cache.map(Cache::new);
    let audit = whole(source_root, out_root, cook, cache.as_ref(), report)?;
    let path = out_root.join(FILE_NAME);
    let text = audit.to_ron().map_err(|error| AuditError::Invalid {
        path: path.clone(),
        why: format!("the report doesn't write as RON: {error}"),
    })?;
    if fs::read(&path).is_ok_and(|bytes| bytes == text.as_bytes()) {
        return Ok(Audited { path, written: Written::UpToDate, audit });
    }
    cook::write_atomically(&path, text.as_bytes())
        .map_err(|source| AuditError::Write { path: path.clone(), source: Box::new(source) })?;
    Ok(Audited { path, written: Written::Written, audit })
}

/// The audit's refusals alone (M6 K4), for a check that cooks without writing the report: the content check
/// runs it, and with it the editor's problems pane and the pre-commit hook, so a slot whose folded material
/// its triangles disagree with is refused there too and not first at a cook. With a `cache` it reads and
/// keeps what [`write()`] does.
pub fn refusals(
    source_root: &Path,
    out_root: &Path,
    cook: Cook,
    cache: Option<&Path>,
    report: &CookReport,
) -> Result<(), AuditError> {
    let cache = cache.map(Cache::new);
    whole(source_root, out_root, cook, cache.as_ref(), report).map(drop)
}

/// The whole report, from the cache where it has it.
fn whole(
    source_root: &Path,
    out_root: &Path,
    cook: Cook,
    cache: Option<&Cache>,
    report: &CookReport,
) -> Result<CookAudit, AuditError> {
    let names = Names { source_root, out_root };
    let mut assets: Vec<(AssetId, CacheKey, String, String)> = report
        .assets
        .iter()
        .map(|asset| (asset.id, asset.key, names.source(&asset.source), names.output(&asset.output)))
        .collect();
    assets.sort();
    let key = CacheKey::audit(AUDITOR, "whole", &(cook.name(), assets));
    // Kept as its RON text: postcard can't leave out a field the report writes only when set.
    if let Some(cache) = cache
        && let Some(bytes) = cache.get(&key)?
        && let Ok(text) = String::from_utf8(bytes)
        && let Ok(kept) = CookAudit::from_ron(&text)
    {
        return Ok(kept);
    }
    let made = audit(source_root, out_root, cook, cache, report);
    unchanged(&report.sources)?;
    let made = made?;
    if let Some(cache) = cache {
        let text = made.to_ron().map_err(|error| AuditError::Invalid {
            path: out_root.join(FILE_NAME),
            why: format!("the report doesn't write as RON: {error}"),
        })?;
        cache.put(&key, text.as_bytes())?;
    }
    Ok(made)
}

/// Refuses to keep anything once a source was found changed since the cook read it, whatever its reader made of that.
fn unchanged(files: &Sources) -> Result<(), AuditError> {
    match files.changed() {
        Some(path) => Err(AuditError::SourceChanged { path: path.to_owned() }),
        None => Ok(()),
    }
}

/// Relative names, with `/` between their parts on every host.
struct Names<'a> {
    source_root: &'a Path,
    out_root: &'a Path,
}

impl Names<'_> {
    fn source(&self, path: &Path) -> String {
        relative(path, self.source_root)
    }

    fn output(&self, path: &Path) -> String {
        relative(path, self.out_root)
    }
}

/// `path` under `root`, with `/` between its parts on every host: how the audit and the asset index name
/// sources and cooked files.
pub(crate) fn relative(path: &Path, root: &Path) -> String {
    let relative = path.strip_prefix(root).unwrap_or(path);
    relative.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The audit of the cook `report` describes: see the [module docs](self).
pub fn audit(
    source_root: &Path,
    out_root: &Path,
    cook: Cook,
    cache: Option<&Cache>,
    report: &CookReport,
) -> Result<CookAudit, AuditError> {
    let names = Names { source_root, out_root };
    let files = &report.sources;
    let sources: HashMap<AssetId, &SourceAsset> =
        report.resolved.iter().map(|asset| (asset.meta.id, asset)).collect();
    let cooked: HashMap<AssetId, &CookedAsset> =
        report.assets.iter().map(|asset| (asset.id, asset)).collect();
    let tree = Tree { sources: &sources, files, cook };

    let (textures, maps) = map_bytes(report, &names)?;

    let material_assets: Vec<(&CookedAsset, &SourceAsset)> = report
        .assets
        .iter()
        .filter_map(|asset| {
            let source = sources.get(&asset.id)?;
            matches!(source.meta.importer, ImportSettings::Material(_)).then_some((asset, *source))
        })
        .collect();
    let material_records = on_workers(&material_assets, |&(asset, source)| {
        cached(cache, files, CacheKey::audit(AUDITOR, "material", &asset.key), || {
            material_record(asset, source, &tree)
        })
    })?;

    // A variant changes what its base draws with. Check those bindings on the same import
    // as the base's own, under the variant key (which holds each replacement and its maps).
    let mut variants: HashMap<AssetId, Vec<Overrides<'_>>> = HashMap::new();
    for asset in &report.assets {
        let Some(source) = tree.source(asset.id) else { continue };
        if !matches!(source.meta.importer, ImportSettings::Variant(_)) {
            continue;
        }
        let path = &source.asset.path;
        let bytes = source.bytes().map_err(|source| AuditError::Read { path: path.clone(), source })?;
        let document = crate::variant::read(&bytes)
            .map_err(|error| AuditError::Invalid { path: path.clone(), why: error.to_string() })?;
        if !document.materials.is_empty() {
            variants.entry(document.base).or_default().push(Overrides {
                path,
                key: asset.key,
                materials: document.materials,
            });
        }
    }

    let mesh_assets: Vec<(&CookedAsset, Option<&SourceAsset>)> = report
        .assets
        .iter()
        .filter(|asset| has_extension(&asset.output, AssetKind::Mesh))
        .map(|asset| {
            (asset, sources.get(&asset.id).copied().filter(|source| source.meta.importer.mesh().is_some()))
        })
        .collect();
    let mesh_records = on_workers(&mesh_assets, |&(asset, source)| {
        // A mesh's slots read its materials, whose keys hold their textures'.
        let mut materials: Vec<(AssetId, CacheKey)> = source
            .and_then(|source| source.meta.importer.mesh())
            .map(|settings| {
                settings.materials.values().filter_map(|id| Some((*id, cooked.get(id)?.key))).collect()
            })
            .unwrap_or_default();
        materials.sort();
        let overrides = variants.get(&asset.id).map_or(&[][..], Vec::as_slice);
        let keys: Vec<_> = overrides.iter().map(|variant| variant.key).collect();
        let key = CacheKey::audit(AUDITOR, "mesh", &(asset.key, materials, keys));
        cached(cache, files, key, || mesh_record(asset, source, overrides, &tree))
    })?;

    let name_of = |id: AssetId| sources.get(&id).map(|source| names.source(&source.path));
    let mut alpha = AlphaCensus::default();
    let mut materials = Vec::new();
    for ((asset, _), record) in material_assets.iter().zip(material_records) {
        let source = names.source(&asset.source);
        alpha.count(&record.family, record.alpha, &source);
        let character = record.character.map(|character| CharacterAudit {
            surface: character.surface,
            regions: character.regions,
            see_through: character.see_through,
            control: character.control.map(|(id, channels)| channels.named(name_of(id))),
            layer_mask: character.layer_mask.map(|(id, channels)| channels.named(name_of(id))),
            fold: character.fold,
        });
        materials.push(MaterialAudit {
            source,
            family: record.family,
            alpha: record.alpha.name().to_owned(),
            character,
        });
    }
    let mut meshes = Vec::new();
    let mut tiling = Vec::new();
    for ((asset, _), record) in mesh_assets.iter().zip(mesh_records) {
        let source = names.source(&asset.source);
        for (slot, alpha_kind) in &record.generated {
            alpha.count(MaterialFamily::AnimeCharacter.name(), *alpha_kind, &format!("{source}#{slot}"));
        }
        tiling.extend(record.slots.iter().filter_map(|slot| {
            slot.tiling.map(|span| TilingSlot { source: source.clone(), slot: slot.slot.clone(), span })
        }));
        let slots = record
            .slots
            .into_iter()
            .map(|slot| SlotAudit {
                slot: slot.slot,
                material: slot.material.and_then(name_of),
                control: slot.control.and_then(name_of),
                triangles: slot.triangles,
                split: slot.split,
                disagreeing: slot.disagreeing,
                straddling: slot.straddling,
            })
            .collect();
        meshes.push(MeshAudit {
            source,
            output: names.output(&asset.output),
            levels: record.levels,
            chain: record.chain,
            slots,
            merged: record.merged,
        });
    }
    materials.sort_by(|a, b| a.source.cmp(&b.source));
    meshes.sort_by(|a, b| (&a.source, &a.output).cmp(&(&b.source, &b.output)));
    alpha.alpha_tested.sort();
    alpha.blended.sort();
    // A mesh cooked to two outputs from one source names its slots twice.
    tiling.sort_by(|a, b| (&a.source, &a.slot).cmp(&(&b.source, &b.slot)));
    tiling.dedup();
    Ok(CookAudit { cook: cook.name().to_owned(), textures, alpha, maps, materials, meshes, tiling })
}

/// What the audit reads beside each asset: every source by ID, the cook's reads of them, and the cook.
struct Tree<'a> {
    sources: &'a HashMap<AssetId, &'a SourceAsset>,
    files: &'a Sources,
    cook: Cook,
}

impl<'a> Tree<'a> {
    fn source(&self, id: AssetId) -> Option<HeldSource<'a>> {
        self.sources.get(&id).map(|asset| HeldSource { asset, files: self.files })
    }
}

fn has_extension(path: &Path, kind: AssetKind) -> bool {
    path.extension().is_some_and(|extension| extension == kind.extension())
}

/// Each texture's bytes, and their sums by class.
fn map_bytes(
    report: &CookReport,
    names: &Names<'_>,
) -> Result<(BTreeMap<String, ClassBytes>, Vec<MapBytes>), AuditError> {
    let mut by_texture: BTreeMap<AssetId, MapBytes> = BTreeMap::new();
    for asset in &report.assets {
        let Some(of) = asset.texture else { continue };
        let bytes = fs::metadata(&asset.output)
            .map_err(|source| AuditError::Read { path: asset.output.clone(), source })?
            .len();
        let map = by_texture.entry(of.texture).or_insert_with(|| MapBytes {
            source: names.source(&asset.source),
            output: String::new(),
            class: of.class.name().to_owned(),
            bytes: 0,
            levels: 0,
        });
        map.bytes += bytes;
        if asset.id == of.texture {
            map.output = names.output(&asset.output);
        } else {
            map.levels += 1;
        }
    }
    let mut maps: Vec<MapBytes> = by_texture.into_values().collect();
    maps.sort_by(|a, b| (&a.source, &a.output).cmp(&(&b.source, &b.output)));
    let mut classes: BTreeMap<String, ClassBytes> = BTreeMap::new();
    for map in &maps {
        let class = classes.entry(map.class.clone()).or_default();
        class.maps += 1;
        class.bytes += map.bytes;
    }
    Ok((classes, maps))
}

/// How a material treats alpha, as its cooked flags say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum AlphaKind {
    Opaque,
    AlphaTested,
    Blended,
}

impl AlphaKind {
    fn of(flags: MaterialFlags) -> Self {
        if flags.contains(MaterialFlags::TRANSPARENT) {
            Self::Blended
        } else if flags.contains(MaterialFlags::ALPHA_TEST) {
            Self::AlphaTested
        } else {
            Self::Opaque
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Opaque => "opaque",
            Self::AlphaTested => "alpha-tested",
            Self::Blended => "blended",
        }
    }
}

impl AlphaCensus {
    fn count(&mut self, family: &str, alpha: AlphaKind, name: &str) {
        let counts = self.families.entry(family.to_owned()).or_default();
        match alpha {
            AlphaKind::Opaque => counts.opaque += 1,
            AlphaKind::AlphaTested => {
                counts.alpha_tested += 1;
                self.alpha_tested.push(name.to_owned());
            }
            AlphaKind::Blended => {
                counts.blended += 1;
                self.blended.push(name.to_owned());
            }
        }
    }
}

/// `job` over every item, on up to [`WORKERS`] threads, its results in the items' order: the first
/// failure, by the items' order, if any fails.
fn on_workers<T: Sync, R: Send>(
    items: &[T],
    job: impl Fn(&T) -> Result<R, AuditError> + Sync,
) -> Result<Vec<R>, AuditError> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<Result<R, AuditError>>>> = Mutex::new(items.iter().map(|_| None).collect());
    let work = || {
        loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(index) else { break };
            let result = job(item);
            results.lock().unwrap_or_else(PoisonError::into_inner)[index] = Some(result);
        }
    };
    let workers = thread::available_parallelism().map_or(1, usize::from).min(WORKERS).min(items.len());
    thread::scope(|scope| {
        for _ in 0..workers {
            thread::Builder::new()
                .stack_size(8 << 20)
                .spawn_scoped(scope, work)
                .expect("the system starts an audit worker");
        }
    });
    results
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .map(|result| result.expect("every item ran"))
        .collect()
}

/// The record `key` holds in `cache`, or `make`'s, kept there.
fn cached<R: Serialize + DeserializeOwned>(
    cache: Option<&Cache>,
    files: &Sources,
    key: CacheKey,
    make: impl FnOnce() -> Result<R, AuditError>,
) -> Result<R, AuditError> {
    if let Some(cache) = cache
        && let Some(bytes) = cache.get(&key)?
        && let Ok(record) = sapphire_serialize::postcard::from_bytes(&bytes)
    {
        return Ok(record);
    }
    let record = make()?;
    unchanged(files)?;
    if let Some(cache) = cache {
        let bytes =
            sapphire_serialize::postcard::to_allocvec(&record).expect("an audit record always encodes");
        cache.put(&key, &bytes)?;
    }
    Ok(record)
}

/// One material document's audit, with maps by ID, as the cache keeps it.
#[derive(Serialize, Deserialize)]
struct MaterialRecord {
    family: String,
    alpha: AlphaKind,
    character: Option<CharacterRecord>,
}

#[derive(Serialize, Deserialize)]
struct CharacterRecord {
    surface: String,
    regions: u32,
    see_through: u32,
    control: Option<(AssetId, Channels)>,
    layer_mask: Option<(AssetId, Channels)>,
    fold: Option<ControlFold>,
}

/// [`MapChannels`] without the map's name.
#[derive(Serialize, Deserialize)]
struct Channels {
    width: u32,
    height: u32,
    regions: Vec<RegionTexels>,
    channels: Vec<ChannelAudit>,
}

impl Channels {
    fn named(self, source: Option<String>) -> MapChannels {
        MapChannels {
            source: source.unwrap_or_default(),
            width: self.width,
            height: self.height,
            regions: self.regions,
            channels: self.channels,
        }
    }
}

fn material_record(
    asset: &CookedAsset,
    source: &SourceAsset,
    tree: &Tree<'_>,
) -> Result<MaterialRecord, AuditError> {
    let path = &source.path;
    let bytes =
        tree.files.bytes(path).map_err(|error| AuditError::Read { path: path.clone(), source: error })?;
    let document = material::read(&bytes)
        .map_err(|error| AuditError::Invalid { path: path.clone(), why: error.to_string() })?;
    let cooked = cook::read_cooked(asset)
        .map_err(|error| AuditError::Read { path: asset.output.clone(), source: error })?;
    let flags = Material::read(&cooked)
        .map_err(|error| AuditError::Invalid { path: asset.output.clone(), why: error.to_string() })?
        .flags();
    let character = match &document {
        AnyMaterialDocument::AnimeCharacter(character) => Some(character_record(character, tree)?),
        _ => None,
    };
    Ok(MaterialRecord { family: document.family().name().to_owned(), alpha: AlphaKind::of(flags), character })
}

fn character_record(
    material: &AnimeCharacterMaterial,
    tree: &Tree<'_>,
) -> Result<CharacterRecord, AuditError> {
    let control =
        material.control_map.map(|id| Ok::<_, AuditError>((id, source_image(id, tree)?))).transpose()?;
    let regions = control.as_ref().and_then(|(_, image)| image.as_ref()).map(RegionIds::of);
    let control_channels = control.as_ref().and_then(|(id, image)| {
        let image = image.as_ref()?;
        Some((*id, channels(image, regions.as_ref(), &[0, 1, 2])))
    });
    let fold = control
        .as_ref()
        .and_then(|(_, image)| image.as_ref())
        .map(|image| ControlFold::of(&fold::verdict(material, image)));
    let layer_mask = match material.layer_mask {
        Some(id) => {
            source_image(id, tree)?.map(|image| (id, channels(&image, regions.as_ref(), &[0, 1, 2, 3])))
        }
        None => None,
    };
    let surface = match material.surface {
        CharacterSurface::Body => "body",
        CharacterSurface::Face(_) => "face",
        CharacterSurface::Hair(_) => "hair",
        CharacterSurface::Eye(_) => "eye",
    };
    Ok(CharacterRecord {
        surface: surface.to_owned(),
        regions: material.regions.len() as u32,
        see_through: material.regions.iter().filter(|region| region.sees_through()).count() as u32,
        control: control_channels,
        layer_mask,
        fold,
    })
}

/// The image the texture `id` cooks from, as its source makes it ([`fold::source_image`]): `None` for an
/// asset that isn't a texture source of this tree.
fn source_image(id: AssetId, tree: &Tree<'_>) -> Result<Option<SourceImage>, AuditError> {
    let Some(source) = tree.source(id) else { return Ok(None) };
    fold::source_image(source).map_err(|why| AuditError::Invalid { path: source.path.clone(), why })
}

/// `image`'s `channels` (0 to 3 for R to A), each by `regions` where there are some.
fn channels(image: &SourceImage, regions: Option<&RegionIds>, channels: &[usize]) -> Channels {
    let (width, height) = (image.width, image.height);
    let region_of = |index: usize| {
        regions.map(|regions| regions.at(index as u32 % width, index as u32 / width, width, height))
    };
    let mut texels: BTreeMap<u8, u32> = BTreeMap::new();
    if regions.is_some() {
        for index in 0..image.pixels.len() {
            *texels.entry(region_of(index).expect("with regions")).or_default() += 1;
        }
    }
    let audits = channels
        .iter()
        .map(|&channel| {
            let (mut min, mut max) = (f32::INFINITY, f32::NEG_INFINITY);
            let mut ranges: BTreeMap<u8, (f32, f32)> = BTreeMap::new();
            for (index, pixel) in image.pixels.iter().enumerate() {
                let value = pixel[channel];
                (min, max) = (min.min(value), max.max(value));
                if let Some(id) = region_of(index) {
                    let range = ranges.entry(id).or_insert((value, value));
                    *range = (range.0.min(value), range.1.max(value));
                }
            }
            let shape = if fold::one_value(min, max) {
                ChannelShape::Constant
            } else if !ranges.is_empty() && ranges.values().all(|&(min, max)| fold::one_value(min, max)) {
                ChannelShape::PerRegion
            } else {
                ChannelShape::Varies
            };
            ChannelAudit {
                channel: ["r", "g", "b", "a"][channel].to_owned(),
                shape,
                min,
                max,
                regions: ranges.into_iter().map(|(id, (min, max))| RegionRange { id, min, max }).collect(),
            }
        })
        .collect();
    Channels {
        width,
        height,
        regions: texels.into_iter().map(|(id, texels)| RegionTexels { id, texels }).collect(),
        channels: audits,
    }
}

/// One mesh's audit, with materials by ID, as the cache keeps it.
#[derive(Serialize, Deserialize)]
struct MeshRecord {
    levels: Vec<CookedLevel>,
    chain: Option<ChainAudit>,
    slots: Vec<SlotRecord>,
    /// The importer's own materials, for slots the sidecar doesn't bind, by slot name.
    generated: Vec<(String, AlphaKind)>,
    merged: Vec<MergedAudit>,
}

#[derive(Serialize, Deserialize)]
struct SlotRecord {
    slot: String,
    material: Option<AssetId>,
    control: Option<AssetId>,
    triangles: u32,
    split: u32,
    disagreeing: Option<u32>,
    straddling: Option<u32>,
    /// Its UVs' span where it passes [`MAX_WRAPS`] with a control map.
    tiling: Option<[f32; 2]>,
    /// Whether the material it draws with folds its control map (M6 K4): its own, or its merge group's where
    /// it merges on the cook.
    folds: bool,
    /// Where it folds and its triangles are held to the map, how many of them the folded material draws in
    /// another region than the bound map would ([`unfolding`]).
    unfolding: Option<u32>,
}

struct Overrides<'a> {
    path: &'a Path,
    key: CacheKey,
    materials: Vec<sapphire_assets::variant::SlotMaterialDocument>,
}

fn mesh_record(
    asset: &CookedAsset,
    source: Option<&SourceAsset>,
    overrides: &[Overrides<'_>],
    tree: &Tree<'_>,
) -> Result<MeshRecord, AuditError> {
    let levels = cooked_levels(asset)?;
    // A source's own mesh: its cells and other parts aren't what its importer reads.
    let Some(source) = source.filter(|source| source.meta.id == asset.id) else {
        return Ok(MeshRecord {
            levels,
            chain: None,
            slots: Vec::new(),
            generated: Vec::new(),
            merged: Vec::new(),
        });
    };
    let path = &source.path;
    let settings = source.meta.importer.mesh().expect("filtered on mesh importers");
    let cook_error = |error| AuditError::Cook { path: path.clone(), source: Box::new(error) };
    let bytes =
        tree.files.bytes(path).map_err(|error| AuditError::Read { path: path.clone(), source: error })?;
    let mut mesh = cook::guarded(path, || {
        let mut mesh = cook::imported_mesh(path, &bytes, &source.meta.importer, tree.cook, tree.files)?;
        if let Some(shared) = cook::source_skin(source, &|id| tree.source(id), tree.cook)? {
            shared.apply(path, &mut mesh)?;
        }
        cook::validate_mesh_inputs(path, &mesh)?;
        Ok(mesh_as_optimized(&mut mesh, settings, path).map(|()| mesh))
    })
    .map_err(cook_error)??;
    let groups = merge_groups(path, settings, tree)?;
    let slots = slot_records(&mesh, settings.lods.is_authored(), &settings.materials, &groups, tree)?;
    refuse_unagreeing_folds(&asset.source, &slots, tree)?;
    for variant in overrides {
        // Merged slots take no overrides (variant::resolve). Use the replacement's own regions.
        let bindings = variant.materials.iter().map(|entry| (entry.slot.clone(), entry.material)).collect();
        let records = slot_records(&mesh, settings.lods.is_authored(), &bindings, &[], tree)?;
        for (index, entry) in variant.materials.iter().enumerate() {
            let slot = records.iter().find(|record| record.slot == entry.slot).ok_or_else(|| {
                AuditError::Invalid {
                    path: variant.path.to_owned(),
                    why: format!("`materials[{index}].slot`: no slot `{}` on {}", entry.slot, path.display()),
                }
            })?;
            refuse_unagreeing_folds(variant.path, std::slice::from_ref(slot), tree).map_err(|error| {
                match error {
                    AuditError::Invalid { path, why } => {
                        AuditError::Invalid { path, why: format!("`materials[{index}].material`: {why}") }
                    }
                    other => other,
                }
            })?;
        }
    }
    let merged = merged_records(&groups);
    let generated = mesh
        .materials
        .iter()
        .filter(|slot| !settings.materials.contains_key(&slot.name))
        .map(|slot| {
            let document = AnyMaterialDocument::AnimeCharacter(slot.generated.clone());
            let slots = document.family().texture_slots().len();
            let flags = document
                .cook(&vec![Swizzle::IDENTITY; slots])
                .map(|material| MaterialFlags::from_bits(material.flags).unwrap_or_default())
                .unwrap_or_default();
            (slot.name.clone(), AlphaKind::of(flags))
        })
        .collect();
    let lod0: u32 = mesh.lods[0].submeshes.iter().map(|submesh| submesh.index_count / 3).sum();
    let chain = optimize::audit_chain(&mut mesh, &settings.lods, settings.outline.weld_tolerance(), &[]);
    let built = chain_levels(lod0, &chain, settings.lods.mobile_skip(), tree.cook);
    if !same_levels(&levels, &built) {
        let why = format!(
            "its cooked levels are {levels:?} and the chain the audit builds from its source {built:?}: the \
             audit's path to LOD0 is no longer the cook's"
        );
        return Err(AuditError::Invalid { path: asset.output.clone(), why });
    }
    Ok(MeshRecord { levels, chain: Some(chain), slots, generated, merged })
}

/// Each level a `cook` keeps of a mesh of `lod0` triangles whose chain the audit built: LOD0 (the vertices
/// its triangles use, no error), then the chain's, less the levels the mobile cook skips (never the last).
fn chain_levels(lod0: u32, chain: &ChainAudit, mobile_skip: u32, cook: Cook) -> Vec<CookedLevel> {
    let first = CookedLevel { triangles: lod0, vertices: chain.vertices, error: 0.0 };
    let mut levels: Vec<CookedLevel> = std::iter::once(first)
        .chain(chain.cooked.iter().map(|level| CookedLevel {
            triangles: level.triangles,
            vertices: level.vertices,
            error: level.error,
        }))
        .collect();
    let skip = match cook {
        Cook::Desktop => 0,
        Cook::Mobile => mobile_skip as usize,
    };
    levels.drain(..skip.min(levels.len() - 1));
    levels
}

/// Whether the levels a mesh cooked are the ones the audit's chain builds: the same triangles and vertices,
/// and errors to the bit, since both run the same simplifier on the same LOD0 and scale its errors alike.
fn same_levels(cooked: &[CookedLevel], built: &[CookedLevel]) -> bool {
    let bits = |level: &CookedLevel| (level.triangles, level.vertices, level.error.to_bits());
    cooked.iter().map(bits).eq(built.iter().map(bits))
}

/// Bakes `mesh` as the cook does before its chain: outlines, and foliage where the sidecar asks.
fn mesh_as_optimized(
    mesh: &mut ImportedMesh,
    settings: &crate::meta::MeshSettings,
    path: &Path,
) -> Result<(), AuditError> {
    bake::outline_normals(mesh, &settings.outline);
    if let Some(settings_foliage) = &settings.foliage {
        foliage::bake(mesh, settings_foliage, settings.outline.weld_tolerance())
            .map_err(|error| AuditError::Invalid { path: path.to_owned(), why: error.to_string() })?;
    }
    Ok(())
}

/// Each cooked level of the mesh `asset`.
fn cooked_levels(asset: &CookedAsset) -> Result<Vec<CookedLevel>, AuditError> {
    let bytes = cook::read_cooked(asset)
        .map_err(|error| AuditError::Read { path: asset.output.clone(), source: error })?;
    let mesh = Mesh::from_cooked(&bytes)
        .map_err(|error| AuditError::Invalid { path: asset.output.clone(), why: error.to_string() })?;
    Ok(mesh
        .lods
        .iter()
        .map(|lod| {
            let mut used: Vec<u32> = lod
                .submeshes
                .iter()
                .flat_map(|submesh| {
                    let range =
                        submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
                    mesh.indices[range].iter().copied()
                })
                .collect();
            let triangles = used.len() / 3;
            used.sort_unstable();
            used.dedup();
            CookedLevel { triangles: triangles as u32, vertices: used.len() as u32, error: lod.error }
        })
        .collect())
}

/// Each material slot of `mesh`'s LOD0 (every level's, where its levels are `authored`, M6 C14), with the material `bindings` gives it and how its triangles agree
/// with that material's control map. A member of one of `groups` (the mesh's merge groups on the audit's
/// cook) draws with its group's material, so it folds where the group does and its IDs are held to the
/// regions the group's material has ([`unfolding`]).
fn slot_records(
    mesh: &ImportedMesh,
    authored: bool,
    bindings: &BTreeMap<String, AssetId>,
    groups: &[MergedGroup],
    tree: &Tree<'_>,
) -> Result<Vec<SlotRecord>, AuditError> {
    let mut records = Vec::with_capacity(mesh.materials.len());
    for (index, slot) in mesh.materials.iter().enumerate() {
        let material = bindings.get(&slot.name).copied();
        let document = match material.and_then(|id| tree.source(id)) {
            Some(source) if matches!(source.meta.importer, ImportSettings::Material(_)) => {
                let bytes = source
                    .bytes()
                    .map_err(|error| AuditError::Read { path: source.path.clone(), source: error })?;
                match material::read(&bytes) {
                    Ok(AnyMaterialDocument::AnimeCharacter(character)) => Some(character),
                    _ => None,
                }
            }
            _ => None,
        };
        let control = document.as_ref().and_then(|document| document.control_map);
        let image = match control {
            Some(id) => source_image(id, tree)?,
            None => None,
        };
        let regions = image.as_ref().map(RegionIds::of);
        let group = groups.iter().find(|group| group.has(&slot.name));
        let folds = match (&document, &image, group) {
            (Some(_), Some(_), Some(group)) => group.fold.is_ok(),
            (Some(document), Some(image), None) => fold::verdict(document, image).is_ok(),
            _ => false,
        };
        // An authored mesh's every level (M6 C14): each has vertices of its own that must agree with the map as
        // LOD0's do. Any other mesh's LOD0: its levels (a foliage bake's, here already) are LOD0's own vertices.
        let levels = if authored { mesh.lods.len() } else { 1 };
        let triangles: Vec<[u32; 3]> = (mesh.lods[..levels].iter())
            .flat_map(|lod| &lod.submeshes)
            .filter(|submesh| submesh.material as usize == index)
            .flat_map(|submesh| {
                let range =
                    submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
                mesh.indices[range].as_chunks::<3>().0.to_vec()
            })
            .collect();
        let agreement = agreement(mesh, &triangles, regions.as_ref());
        let unfolding = match (&document, &regions) {
            (Some(document), Some(regions)) if folds && agreement.held => {
                // The regions of the material the slot draws with: its group's, the standing member's, where
                // it merges. A member's map names only its own regions (`merge::Reason::ControlId`), so only
                // its vertices can reach past them, and the group's shader takes those as its own.
                let drawn = group.map_or(document.regions.len(), MergedGroup::regions);
                let last = u8::try_from(drawn.max(1) - 1).unwrap_or(u8::MAX);
                Some(unfolding(mesh, &triangles, regions, last))
            }
            _ => None,
        };
        records.push(SlotRecord {
            slot: slot.name.clone(),
            material,
            control,
            triangles: triangles.len() as u32,
            split: agreement.split,
            disagreeing: agreement.held.then_some(agreement.disagreeing),
            straddling: agreement.held.then_some(agreement.straddling),
            tiling: agreement.tiling,
            folds,
            unfolding,
        });
    }
    records.sort_by(|a, b| a.slot.cmp(&b.slot));
    Ok(records)
}

/// Refuses a slot of the mesh at `source` that draws with a material whose cook folds its control map (M6
/// K4), its own or its merge group's, unless every triangle agrees with the map, by the regions the shader
/// picks ([`unfolding`]): a folded material shades each pixel by its vertices' region IDs, and a mesh without
/// `_MATERIAL_ID` would draw region 0 everywhere.
fn refuse_unagreeing_folds(source: &Path, slots: &[SlotRecord], tree: &Tree<'_>) -> Result<(), AuditError> {
    let name = |id: Option<AssetId>| {
        id.and_then(|id| tree.sources.get(&id))
            .map_or_else(String::new, |source| source.path.display().to_string())
    };
    // The first slot that doesn't agree is refused; the rest wait for the next cook.
    if let Some(slot) = slots.iter().find(|slot| slot.folds && slot.unfolding != Some(0)) {
        let how = match slot.unfolding {
            Some(count) => {
                format!(
                    "{count} of its {} triangles (on every level it models) disagree with the map's regions",
                    slot.triangles
                )
            }
            None => format!(
                "its UVs span more than {MAX_WRAPS} of the map's repeats, so nothing shows they agree"
            ),
        };
        let why = format!(
            "slot `{}` binds {}, whose cook folds its control map {} into its regions, but {how}: a folded \
             material takes each pixel's region from its vertices' `_MATERIAL_ID`, so give the mesh the IDs the \
             map paints, or set `control_fold: false` on the material",
            slot.slot,
            name(slot.material),
            name(slot.control),
        );
        return Err(AuditError::Invalid { path: source.to_owned(), why });
    }
    Ok(())
}

/// One of a mesh's merge groups on the audit's cook (M5 L15), with its control fold as its cook decides it:
/// by its members' own maps (M6 K4).
struct MergedGroup {
    plan: merge::GroupPlan,
    fold: Result<fold::Values, Kept>,
}

impl MergedGroup {
    /// Whether the slot named `slot` is one of its members.
    fn has(&self, slot: &str) -> bool {
        self.plan.members.iter().any(|member| member.slot == slot)
    }

    /// How many regions its material has: the standing member's, whose document it is.
    fn regions(&self) -> usize {
        self.plan.members[self.plan.standing].document.regions.len()
    }

    /// Whether its material binds a control map: all its members' do, or none (`merge::Reason::Differs`).
    fn has_control(&self) -> bool {
        self.plan.members.iter().any(|member| member.document.control_map.is_some())
    }
}

/// The merge groups of the mesh at `path` on the audit's cook, each with its control fold.
fn merge_groups(
    path: &Path,
    settings: &crate::meta::MeshSettings,
    tree: &Tree<'_>,
) -> Result<Vec<MergedGroup>, AuditError> {
    if !merge::merges(settings, tree.cook) {
        return Ok(Vec::new());
    }
    let invalid = |why: String| AuditError::Invalid { path: path.to_owned(), why };
    let lookup = |id| tree.source(id);
    let plans = merge::plan(settings, tree.cook, &lookup).map_err(|error| invalid(error.to_string()))?;
    plans
        .into_iter()
        .map(|plan| {
            let fold = plan.control_fold(&lookup).map_err(|error| invalid(error.to_string()))?;
            Ok(MergedGroup { plan, fold })
        })
        .collect()
}

/// The control fold of each of `groups` whose material has a control map (M5 L15, M6 K4).
fn merged_records(groups: &[MergedGroup]) -> Vec<MergedAudit> {
    let mut merged: Vec<MergedAudit> = groups
        .iter()
        .filter(|group| group.has_control())
        .map(|group| MergedAudit { group: group.plan.name.clone(), fold: ControlFold::of(&group.fold) })
        .collect();
    merged.sort_by(|a, b| a.group.cmp(&b.group));
    merged
}

/// How a slot's triangles agree with their region IDs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Agreement {
    /// Triangles whose vertices hold different IDs.
    split: u32,
    /// Triangles split, or whose ID differs from the control map's at a texel they cover.
    disagreeing: u32,
    /// Triangles covering the control map's texels of more than one ID.
    straddling: u32,
    /// Whether the triangles were held to a control map: there is one, and their UVs span at most
    /// [`MAX_WRAPS`] of its repeats on each axis.
    held: bool,
    /// Their UVs' span in repeats, across then down, where there is a control map and it passes
    /// [`MAX_WRAPS`] on an axis, so that they weren't held to it.
    tiling: Option<[f32; 2]>,
}

/// How `triangles` of `mesh` agree among their vertices and with `regions`, if there is a control map and
/// they span at most [`MAX_WRAPS`] of its repeats: a triangle covers each texel whose centre lies in it in UV
/// space (edges included, UVs wrapping as a repeating sampler's do), or, covering none, the texel under its
/// centroid.
fn agreement(mesh: &ImportedMesh, triangles: &[[u32; 3]], regions: Option<&RegionIds>) -> Agreement {
    let span = uv_span(mesh, triangles);
    let within = span.iter().all(|&repeats| repeats <= MAX_WRAPS);
    let tiling = (regions.is_some() && !within).then_some(span);
    let regions = regions.filter(|_| within);
    let mut agreement = Agreement { held: regions.is_some(), tiling, ..Agreement::default() };
    for triangle in triangles {
        let vertices = triangle.map(|index| &mesh.vertices[index as usize]);
        let ids = vertices.map(|vertex| vertex.flags.bits() & VertexFlags::MATERIAL_ID_MASK);
        let split = ids[0] != ids[1] || ids[1] != ids[2];
        agreement.split += u32::from(split);
        let covered = regions.map_or(0, |regions| covered_ids(regions, vertices.map(|vertex| vertex.uv)));
        let disagrees = split || covered & !(1 << ids[0]) != 0;
        agreement.disagreeing += u32::from(disagrees);
        agreement.straddling += u32::from(covered.count_ones() > 1);
    }
    agreement
}

/// How many of `triangles` of `mesh` a folded material draws in another region than its bound control map
/// `regions` would (M6 K4): split, or covering a texel of another region, once each ID is the region the
/// shader picks for it, one past `last` (the material's last region) clamped to it, the vertices' and the
/// map's alike, as the fold groups the map's texels (`fold::fold`). So IDs past the material's regions on
/// both sides agree, and only a pixel that would draw another region's values counts. Covered as
/// [`agreement`] covers.
fn unfolding(mesh: &ImportedMesh, triangles: &[[u32; 3]], regions: &RegionIds, last: u8) -> u32 {
    let last = last.min(VertexFlags::MATERIAL_ID_MASK);
    // The IDs `covered_ids` found, each past `last` taken as `last`.
    let picked = |covered: u8| (covered & !(u8::MAX << last)) | (u8::from(covered >> last != 0) << last);
    let unfolds = |triangle: &[u32; 3]| {
        let vertices = triangle.map(|index| &mesh.vertices[index as usize]);
        let ids = vertices.map(|vertex| (vertex.flags.bits() & VertexFlags::MATERIAL_ID_MASK).min(last));
        let covered = picked(covered_ids(regions, vertices.map(|vertex| vertex.uv)));
        ids[0] != ids[1] || ids[1] != ids[2] || covered & !(1 << ids[0]) != 0
    };
    triangles.iter().filter(|triangle| unfolds(triangle)).count() as u32
}

/// How many repeats of a map `triangles`' UVs span, across then down: at most [`MAX_WRAPS`] on each axis
/// keeps testing each texel centre their boxes cover within a few times the map's texels a triangle.
fn uv_span(mesh: &ImportedMesh, triangles: &[[u32; 3]]) -> [f32; 2] {
    let mut uvs = triangles.iter().flatten().map(|&index| mesh.vertices[index as usize].uv);
    let Some(first) = uvs.next() else { return [0.0; 2] };
    let (low, high) = uvs.fold((first, first), |(low, high), uv| {
        ([low[0].min(uv[0]), low[1].min(uv[1])], [high[0].max(uv[0]), high[1].max(uv[1])])
    });
    [high[0] - low[0], high[1] - low[1]]
}

/// The IDs of `regions` a triangle at `uvs` covers, a bit each.
fn covered_ids(regions: &RegionIds, uvs: [[f32; 2]; 3]) -> u8 {
    let (width, height) = (regions.width as f32, regions.height as f32);
    let points = uvs.map(|[u, v]| [u * width, v * height]);
    let id_at = |x: i64, y: i64| {
        let x = x.rem_euclid(i64::from(regions.width)) as usize;
        let y = y.rem_euclid(i64::from(regions.height)) as usize;
        regions.ids[y * regions.width as usize + x]
    };
    // Twice the signed area of (a, b, c).
    let edge =
        |a: [f32; 2], b: [f32; 2], c: [f32; 2]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let area = edge(points[0], points[1], points[2]);
    let lowest = |axis: usize| points.iter().map(|point| point[axis]).fold(f32::INFINITY, f32::min);
    let highest = |axis: usize| points.iter().map(|point| point[axis]).fold(f32::NEG_INFINITY, f32::max);
    let (x0, x1) = ((lowest(0) - 0.5).ceil() as i64, (highest(0) - 0.5).floor() as i64);
    let (y0, y1) = ((lowest(1) - 0.5).ceil() as i64, (highest(1) - 0.5).floor() as i64);
    let mut covered = 0u8;
    if area != 0.0 {
        for y in y0..=y1 {
            for x in x0..=x1 {
                let centre = [x as f32 + 0.5, y as f32 + 0.5];
                let weights = [
                    edge(points[1], points[2], centre),
                    edge(points[2], points[0], centre),
                    edge(points[0], points[1], centre),
                ];
                if weights.iter().all(|&weight| weight * area >= 0.0) {
                    covered |= 1 << id_at(x, y);
                }
            }
        }
    }
    if covered == 0 {
        let centroid = [0, 1].map(|axis| points.iter().map(|point| point[axis]).sum::<f32>() / 3.0);
        covered = 1 << id_at(centroid[0].floor() as i64, centroid[1].floor() as i64);
    }
    covered
}

#[cfg(test)]
mod tests;
