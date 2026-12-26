//! Ambient probe grids (M1 W5): `.probes.ron` documents baked to `.sprobe` (spec §5.27, the
//! renderer's `ambient` module for how the grid is lit and sampled).
//!
//! A probe grid source is a RON document ([`ProbeGridDocument`]) naming what the grid sees, the
//! zone's meshes by ID, each placed where the zone puts it, and the box the probes fill, with a
//! sidecar like any asset (`importer: ProbeGrid(())`). Its types are plain data in `sapphire_zone`
//! ([`sapphire_zone::probe_grid`], M6 T21b), so the editor can make and edit one, and are
//! re-exported here. The bake reads the meshes as they cooked,
//! the materials their slots name and those materials' color maps, and time of day's default
//! day for the keys' light, all of it part of the cache key ([`Dependency::Asset`] for every
//! mesh and material, by key, and the keys as the bake reads them, resolved: each key's hour,
//! light, shadow tint, sky radiance and emission scale by their bits, so a change to the timeline
//! or to the code that resolves it, time of day's evaluation, its key light, the celestial sphere
//! or `sky_radiance`, bakes again): a changed mesh, material, map or key bakes the grid again,
//! and an unchanged tree takes it from the cache.
//!
//! The default day is read from its document in the repository the tool was built in
//! ([`default_day_path`]), the file `sapphire_world` compiles in, and resolved by time of day's
//! model (`sapphire_tod`) under the renderer's sky model (`sapphire_look`). The tool links
//! neither the renderer, which compiles its shaders in, nor the world, which compiles the day in:
//! a shader edit costs the next cook nothing, and an edit to the day only the bakes it changes
//! (M1 A8's follow-up).
//!
//! # The bake ([`bake::bake`])
//!
//! On the CPU, on every core, deterministic: scalar `f32` arithmetic in a fixed order, a ray
//! set shared by every probe, turned per probe by its place on the lattice the bounds set (and per
//! surfel by its triangle and its place on it), and every result written to its own
//! slot, so the same inputs give the same bytes on every machine.
//!
//! 1. **Bricks.** The box is cut into bricks of 4³ cells, [`ProbeGridDocument::spacing`] apart. A
//!    brick is kept when any triangle passes through its box grown by one cell on every side, so
//!    every surface has probes around it, on both sides of a thin wall, and the empty air above
//!    and the solid ground below get none. Kept bricks list their 5³ probes, each stored once.
//!    First the box grows a cell or two past each face that the lookups of geometry inside the
//!    document's [bounds](ProbeGridDocument::bounds) would come within a cell of, at the shader's
//!    normal and view biases ([`bake::margin`], M6 E3a), on the lattice the bounds set, so no
//!    probe moves: the renderer fades the grid out over the last cell before its edge, and a
//!    ground less than a cell over the box's floor faded everywhere. A cook that grows a box says
//!    so (`note:`).
//! 2. **Surfels** carry light between surfaces: points spread over every triangle within 6 m of
//!    the box, [`ProbeGridDocument::surfel_spacing`] apart. Each casts rays over its hemisphere
//!    for its own sky visibility and to find the surfels it sees.
//! 3. **Direct light**, per time-of-day key: the key's sun or moon through W4's environment
//!    shading (wrapped Lambert on the lit side, a shadow ray, and in shadow the key's shadow tint
//!    times the material's kept), plus the key's sky through the surfel's visibility, times the
//!    albedo, plus emission (the lanterns light their surroundings), as much of it as the key's
//!    emission scale shows (M1 W1's keyed emission) but for the material's steady share, as the
//!    renderer draws it: a lantern dark by day lights nothing in the day's keys. The sky is
//!    [`sky_radiance`]: the key's gradient at its authored ambient strength, as the renderer
//!    relights it.
//! 4. **Bounces:** [`ProbeGridDocument::bounces`] − 1 passes in which every surfel adds the light
//!    the surfels it sees sent in the last pass, times its albedo. One bounce is surfaces lit
//!    directly; two adds light that went from one surface to another first.
//! 5. **Probes** cast [`ProbeGridDocument::rays`] rays over the sphere. Rays that escape make the
//!    sky visibility (L1 or L2 SH, [`ProbeGridDocument::visibility`]); rays that hit a surfel
//!    record its light under every key, projected per channel to L1 and convolved to irradiance:
//!    the bounce, times [`ProbeGridDocument::bounce_strength`]. Six more rays along the axes
//!    measure how far the probe sees, for the renderer's leak test.
//! 6. **Probes inside geometry** see backfaces (more than a tenth of their rays): they take the
//!    mean of their open neighbors and stay marked invalid.
//!
//! Hits outside the surfels' reach (the far hills) are lit directly where they are hit, under the
//! open sky.
//!
//! # What the bake sees of each material
//!
//! - **Fog cards** (M1 W3) not at all: transparent fog neither hides the sky nor bounces light.
//! - **Foliage's alpha-tested cards** (M1 W6) as the renderer draws them, never as solid quads:
//!   a ray reaching a card reads its coverage (the color map's alpha times the base color's) at
//!   the hit's texture coordinates, from the map's nearest texel, and passes below the cutoff,
//!   so a canopy hides the sky and bounces its leaves' color through its leaves alone, and its
//!   shadow rays cut out as its shadow maps do. Cards are two-sided, as they are drawn: a ray
//!   meeting a card's back meets leaves, not the inside of geometry, and the leak test's rays
//!   pass them, since a leaf is no wall between two probes. Surfels sit only where a card is
//!   drawn, facing the side its volume normal does. Their color is the covered texels' mean
//!   through the middle of the color gradient. A material nothing of which is drawn bakes as
//!   none.
//! - **Everything else** solid, by its base color times its color map's mean.
//!
//! A map reads as its texture's cook reads it ([`texture::import`]), so bounced light and what the
//! renderer samples start from the same values: an EXR emission map's light past one, and an integer
//! one's sRGB, whichever class it is.

pub mod bake;
pub(crate) mod bvh;
#[cfg(test)]
mod tests;

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use glam::{Quat, Vec2, Vec3, Vec4};
use sapphire_assets::AssetId;
use sapphire_assets::material::{AnyMaterialDocument, FoliageMaterial, MaterialFamily};
use sapphire_assets::mesh::{Mesh, SlotMaterial};
use sapphire_assets::probes::{ProbeGrid, ProbeGridError};
use sapphire_look::sky::sky_radiance;
use sapphire_math::det;
use sapphire_serialize::{DocumentError, postcard};
use sapphire_tod::TodTimeline;
use serde::{Deserialize, Serialize};

use crate::bake::foliage::impostor::{Frame, ImpostorMap, ImpostorMaterial, ImpostorScene, ImpostorTriangle};
use crate::cache::{Cache, CacheKey, Dependency, Stage};
use crate::cook::Cook;
use crate::meta::{ImportSettings, MeshSettings};
use crate::sources::Sources;
use crate::texture::{self, TextureError};
use bake::margin::Growth;
use bake::{BakeError, BakeKey, BakeMaterial, BakeScene, BakeSettings, BakeTriangle, Cutout};

pub use sapphire_zone::probe_grid::{
    BakeBounds, BakeMesh, BakeTimeline, PerCook, ProbeGridDocument, ShOrder,
};

/// Reading the document, as cache keys know it. Bump the version whenever its output changes
/// for the same file.
pub const IMPORTER: Stage = Stage { name: "probe grid document", version: 1 };

/// The bake and the `.sprobe` writer. Bump the version whenever they change output for the same
/// document and inputs.
///
/// 3: color maps read as their textures' cook reads them, past one and at their own depth (the
/// review's AST-003).
/// 4: equal-distance ray hits consistently choose the lowest accepted triangle index.
/// 5: placed meshes turn through `sapphire_math::det` (M4 C3).
/// 6: the box grows a cell or two on each face that lookups of geometry inside it come within a
/// cell of, and each probe's and surfel's rays turn by its place, not its index in a list (M6 E3a).
/// 7: include procedural surface colours in the light bake.
/// 8: allow for interpolated normals and keep parallel rays on box faces.
pub const COOKER: Stage = Stage { name: "sprobe bake", version: 8 };

/// What a probe grid source's file name ends with.
pub const SOURCE_SUFFIX: &str = ".probes.ron";

/// The resolved keys' place among the cache key's dependencies: hashed, not read from a file.
const KEYS_DEPENDENCY: &str = "resolved time-of-day keys";

/// The default day's document, `crates/sapphire_world/default_day.ron`: the file the runtime
/// compiles in (`sapphire_world::tod::default_day`), found from this crate's place in the
/// repository at compile time, as development builds find the engine's own sources. The tool
/// runs in the repository it was built in; the bake reads the file on every cook, so editing it
/// rebuilds nothing.
pub fn default_day_path() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/sapphire_world/default_day.ron"))
}

/// Import settings for probe grids: none yet. A struct, so settings can join without changing
/// existing sidecars.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProbeGridSettings {}

/// A mesh a bake sees, where it stands: `rotation · (scale × p) + translation`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlacedMesh {
    pub mesh: AssetId,
    pub rotation: Quat,
    pub translation: Vec3,
    /// A negative axis mirrors.
    pub scale: Vec3,
}

impl From<&BakeMesh> for PlacedMesh {
    fn from(placed: &BakeMesh) -> Self {
        Self {
            mesh: placed.mesh,
            rotation: det::quat_from_rotation_y(placed.yaw.to_radians()),
            translation: Vec3::from(placed.translation),
            scale: Vec3::ONE,
        }
    }
}

/// What the probe cook needs of another asset of the content tree.
#[derive(Clone, Copy, Debug)]
pub struct ProbeInput<'a> {
    pub source: &'a Path,
    pub settings: &'a ImportSettings,
    /// Whether it cooks to a mesh: a mesh source's own asset, or a zone's merged mesh of a place.
    pub mesh: bool,
    /// Its cooked file and key, once cooked.
    pub cooked: Option<(&'a Path, CacheKey)>,
    /// Its cooked file's bytes' hash, once cooked and known: what a mesh's slots are kept under ([`MeshSlots`]).
    pub output_hash: Option<blake3::Hash>,
    /// What reads its source: a bake reads its materials' documents and their maps long after they've cooked.
    pub files: &'a Sources,
    /// What each cooked mesh's slots name, read once a cook ([`MeshSlots`]).
    pub slots: &'a MeshSlots<'a>,
}

/// The material assets each cooked mesh's slots name (M6 C11c), and its bounds, by which a zone's shelter tiles have
/// their cells (`mesh_bounds`): by its cooked file and key, read for the first key that asks and kept for the cook,
/// and in the content cache by the cooked bytes' own hash (`MESH_SLOTS`), so a cook of nothing new reads no mesh.
/// Every probe grid and zone's reflection probes, and a forest's impostors and sets, read their meshes for their
/// materials: a `budget` no-op cook read cooked meshes 1,035 times so, 834 meshes, the district's cells among them.
/// A mesh has cooked, under that key, before any key that reads it is worked out, and nothing writes its file again
/// in the cook, so one reading stands for every one; a reading kept is kept under the hash of the bytes it read.
#[derive(Debug, Default)]
pub struct MeshSlots<'a> {
    cache: Option<&'a Cache>,
    kept: Mutex<HashMap<(PathBuf, CacheKey), Arc<MaterialIds>>>,
}

/// A cooked mesh's slots' material assets, in slot order, and its bounds, as [`MeshSlots`] keeps them.
#[derive(Debug, Serialize, Deserialize)]
struct MaterialIds {
    all: Vec<AssetId>,
    /// Nonempty LOD0 submeshes of a static foliage mesh, in draw order.
    field: Vec<AssetId>,
    /// Its box's least and greatest corners, in the mesh's space.
    bounds: [[f32; 3]; 2],
}

/// The stage that reads a cooked mesh's slots' materials, what [`MeshSlots`] keeps in the cache: bump it when
/// [`material_ids`] reads otherwise.
pub(crate) const MESH_SLOTS: Stage = Stage { name: "mesh slots' materials", version: 3 };

impl<'a> MeshSlots<'a> {
    /// What reads cooked meshes' slots, kept in `cache` too.
    pub fn new(cache: Option<&'a Cache>) -> Self {
        Self { cache, kept: Mutex::default() }
    }

    /// The material assets the slots of the mesh cooked to `path` under `key` name, in slot order: from the cache
    /// under its bytes' `hash` where that's known and kept.
    fn material_ids(
        &self,
        path: &Path,
        key: CacheKey,
        hash: Option<blake3::Hash>,
    ) -> Result<Arc<MaterialIds>, ProbeCookError> {
        let entry = (path.to_owned(), key);
        if let Some(ids) = self.kept.lock().unwrap_or_else(PoisonError::into_inner).get(&entry) {
            return Ok(Arc::clone(ids));
        }
        let cache_error =
            |error: crate::cache::CacheError| ProbeCookError::Read { path: error.path, source: error.source };
        let cached = match (self.cache, hash) {
            (Some(cache), Some(hash)) => cache
                .get(&CacheKey::parsed(&hash, MESH_SLOTS))
                .map_err(cache_error)?
                .and_then(|bytes| postcard::from_bytes::<MaterialIds>(&bytes).ok()),
            _ => None,
        };
        // Two threads asking at once may both read it: either reading is the same.
        let ids = match cached {
            Some(ids) => ids,
            None => {
                let bytes = read_cooked(path)?;
                let ids = material_ids(&mesh_of(path, &bytes)?);
                if let Some(cache) = self.cache {
                    let encoded = postcard::to_allocvec(&ids).expect("asset IDs always encode");
                    cache
                        .put(&CacheKey::parsed(&blake3::hash(&bytes), MESH_SLOTS), &encoded)
                        .map_err(cache_error)?;
                }
                ids
            }
        };
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Arc::clone(kept.entry(entry).or_insert_with(|| Arc::new(ids))))
    }

    /// How many meshes it has read, or taken from the cache.
    #[cfg(test)]
    pub(crate) fn read(&self) -> usize {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

/// Errors from cooking a probe grid.
#[derive(Debug, thiserror::Error)]
pub enum ProbeCookError {
    #[error("the document isn't UTF-8")]
    NotUtf8(#[from] std::str::Utf8Error),
    #[error("not a probe grid document")]
    Document(#[source] Box<DocumentError>),
    #[error("{id} is not a mesh of this content tree, cooked before the grid")]
    NotAMesh { id: AssetId },
    #[error("failed to read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("cooked mesh {} doesn't read", path.display())]
    Mesh {
        path: PathBuf,
        #[source]
        source: sapphire_assets::mesh::MeshError,
    },
    #[error("{} is not a time-of-day timeline", path.display())]
    Timeline {
        path: PathBuf,
        #[source]
        source: Box<DocumentError>,
    },
    #[error("{} is not a material document", path.display())]
    Material {
        path: PathBuf,
        #[source]
        source: Box<DocumentError>,
    },
    #[error("procedural map {} doesn't read", path.display())]
    Procedural {
        path: PathBuf,
        #[source]
        source: Box<crate::procedural::ProceduralError>,
    },
    #[error("color map {} doesn't decode", path.display())]
    Image {
        path: PathBuf,
        #[source]
        source: Box<TextureError>,
    },
    #[error(transparent)]
    Bake(#[from] BakeError),
    #[error("the baked grid is invalid")]
    Invalid(#[from] ProbeGridError),
}

/// Whether `path` names a probe grid source.
pub fn is_source(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(SOURCE_SUFFIX))
}

/// The cooked file a probe grid source at `relative` writes: `courtyard.probes.ron` →
/// `courtyard.sprobe`.
pub fn output_path(relative: &Path, extension: &str) -> PathBuf {
    let stem = crate::meta::source_stem(relative, SOURCE_SUFFIX);
    relative.with_file_name(format!("{stem}.{extension}"))
}

/// Reads a probe grid document.
pub fn read(bytes: &[u8]) -> Result<ProbeGridDocument, ProbeCookError> {
    sapphire_serialize::from_ron(std::str::from_utf8(bytes)?)
        .map_err(|error| ProbeCookError::Document(Box::new(error)))
}

/// Everything besides the document that baking it reads: every mesh and every material their
/// slots name, by their keys, and the timeline. Checks that each mesh is one of the tree's,
/// cooked.
pub fn dependencies<'a>(
    document: &ProbeGridDocument,
    source: &Path,
    files: &Sources,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Vec<Dependency>, ProbeCookError> {
    scene_dependencies(
        document.meshes.iter().map(|placed| placed.mesh),
        &document.timeline,
        source,
        files,
        input,
    )
}

/// What a reading of `meshes`' shapes alone reads: each mesh once, by its key, in their
/// IDs' order, however often it's placed. Checks that each is one of the tree's, cooked.
pub fn mesh_dependencies<'a>(
    meshes: impl Iterator<Item = AssetId>,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Vec<Dependency>, ProbeCookError> {
    let mut keys = BTreeMap::new();
    for mesh in meshes {
        if let Entry::Vacant(entry) = keys.entry(mesh) {
            entry.insert(cooked_mesh(mesh, &input)?.1);
        }
    }
    Ok(by_key(keys))
}

/// Assets read, each once by its key, in their IDs' order.
fn by_key(keys: BTreeMap<AssetId, CacheKey>) -> Vec<Dependency> {
    keys.into_iter().map(|(id, key)| Dependency::Asset { id, key }).collect()
}

/// What a field kind and its impostor read: its mesh and every material its slots name.
/// None if the renderer cannot draw the cooked mesh in the field.
pub(crate) fn field_dependencies<'a>(
    mesh: AssetId,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Option<Vec<Dependency>>, ProbeCookError> {
    let (path, key, hash, slots) = cooked_mesh_slots(mesh, &input)?;
    for &id in &slots.material_ids(path, key, hash)?.field {
        if foliage_document(id, &input)?.is_some() {
            return impostor_dependencies(mesh, input).map(Some);
        }
    }
    Ok(None)
}

/// The mesh and every material its slots name, including slots unused by LOD0.
fn impostor_dependencies<'a>(
    mesh: AssetId,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Vec<Dependency>, ProbeCookError> {
    let (path, key, hash, slots) = cooked_mesh_slots(mesh, &input)?;
    let mut dependencies = vec![Dependency::Asset { id: mesh, key }];
    for &id in &slots.material_ids(path, key, hash)?.all {
        if let Some((_, key)) = input(id).and_then(|material| material.cooked) {
            dependencies.push(Dependency::Asset { id, key });
        }
    }
    Ok(dependencies)
}

/// What a bake of `meshes` under `timeline` reads, for a source at `source`: each mesh and every material
/// its slots name, each once by its key, and the keys as they resolve. A mesh is read once, however often it's
/// placed. Checks that each mesh is one of the tree's, cooked.
pub fn scene_dependencies<'a>(
    meshes: impl Iterator<Item = AssetId>,
    timeline: &BakeTimeline,
    source: &Path,
    files: &Sources,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Vec<Dependency>, ProbeCookError> {
    let mut dependencies = surface_dependencies(meshes, input)?;
    dependencies.push(Dependency::File {
        path: KEYS_DEPENDENCY.to_owned(),
        hash: keys_hash(&keys(timeline, source, files)?),
    });
    Ok(dependencies)
}

/// The surfaces present in a probe scene also determine shelter. A transparent
/// foliage slot can disappear when either its alpha cutoff or its map changes.
pub(crate) fn surface_dependencies<'a>(
    meshes: impl Iterator<Item = AssetId>,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Vec<Dependency>, ProbeCookError> {
    let mut cooked = BTreeMap::new();
    let mut read = HashSet::new();
    for mesh in meshes {
        if !read.insert(mesh) {
            continue;
        }
        let (path, key, hash, slots) = cooked_mesh_slots(mesh, &input)?;
        cooked.insert(mesh, key);
        for &id in &slots.material_ids(path, key, hash)?.all {
            if let Some((_, key)) = input(id).and_then(|material| material.cooked) {
                cooked.insert(id, key);
            }
        }
    }
    Ok(by_key(cooked))
}

/// Bakes `document` for `cook`: the cooked grid's bytes, read back through the runtime's checks, and how
/// far the bake grew its box past the document's bounds ([`Growth`]).
pub fn cook<'a>(
    document: &ProbeGridDocument,
    source: &Path,
    cook: Cook,
    files: &Sources,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<(Vec<u8>, Growth), ProbeCookError> {
    let placed: Vec<PlacedMesh> = document.meshes.iter().map(PlacedMesh::from).collect();
    let scene = scene(&placed, &input)?;
    let keys = keys(&document.timeline, source, files)?;
    let settings = settings(document, cook);
    let (grid, growth) = bake::bake(&scene, &keys, &settings)?;
    let bytes = grid.to_cooked().map_err(ProbeGridError::Cooked)?;
    ProbeGrid::read(&bytes)?;
    Ok((bytes.into_vec(), growth))
}

/// The bake's settings for `cook`.
pub fn settings(document: &ProbeGridDocument, cook: Cook) -> BakeSettings {
    BakeSettings {
        min: Vec3::from(document.bounds.min),
        max: Vec3::from(document.bounds.max),
        spacing: cook.pick(document.spacing),
        visibility_coefficients: cook.pick(document.visibility).coefficients(),
        probe_rays: cook.pick(document.rays),
        surfel_rays: document.surfel_rays,
        surfel_spacing: document.surfel_spacing,
        bounces: document.bounces,
        bounce_strength: document.bounce_strength,
    }
}

/// The blake3 hash of the bits of `keys`, in order.
fn keys_hash(keys: &[BakeKey]) -> blake3::Hash {
    let mut hasher = blake3::Hasher::new();
    for key in keys {
        let values = [key.hours]
            .into_iter()
            .chain(key.to_light.to_array())
            .chain(key.radiance.to_array())
            .chain(key.shadow_tint.to_array())
            .chain(key.sky.iter().flatten().copied())
            .chain([key.emission]);
        for value in values {
            hasher.update(&value.to_bits().to_le_bytes());
        }
    }
    hasher.finalize()
}

/// The timeline a grid is baked under, read from its document, the file at `grid`.
pub fn timeline(
    timeline: &BakeTimeline,
    grid: &Path,
    files: &Sources,
) -> Result<TodTimeline, ProbeCookError> {
    let path = match timeline {
        BakeTimeline::DefaultDay => default_day_path().to_owned(),
        BakeTimeline::Document(relative) => grid.parent().unwrap_or(Path::new("")).join(relative),
    };
    let text = files.text(&path).map_err(|source| ProbeCookError::Read { path: path.clone(), source })?;
    TodTimeline::from_ron(&text).map_err(|source| ProbeCookError::Timeline { path, source: Box::new(source) })
}

/// Every key of the timeline, lit as time of day lights it.
pub fn keys(timeline: &BakeTimeline, grid: &Path, files: &Sources) -> Result<Vec<BakeKey>, ProbeCookError> {
    let timeline = self::timeline(timeline, grid, files)?;
    Ok(timeline
        .keys()
        .iter()
        .map(|key| {
            let look = timeline.evaluate(key.time);
            let light = look.key_light();
            BakeKey {
                hours: key.time,
                to_light: -light.direction.normalize_or(Vec3::NEG_Y),
                radiance: light.color * light.intensity.max(0.0),
                shadow_tint: look.shadow_tint,
                sky: sky_radiance(&look.sky, &look.ambient),
                emission: look.emission,
            }
        })
        .collect())
}

fn cooked_mesh<'a>(
    id: AssetId,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<(&'a Path, CacheKey), ProbeCookError> {
    input(id).filter(|input| input.mesh).and_then(|input| input.cooked).ok_or(ProbeCookError::NotAMesh { id })
}

/// [`cooked_mesh`], with its bytes' hash where known and what reads its slots.
fn cooked_mesh_slots<'a>(
    id: AssetId,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<(&'a Path, CacheKey, Option<blake3::Hash>, &'a MeshSlots<'a>), ProbeCookError> {
    let input = input(id).filter(|input| input.mesh).ok_or(ProbeCookError::NotAMesh { id })?;
    let (path, key) = input.cooked.ok_or(ProbeCookError::NotAMesh { id })?;
    Ok((path, key, input.output_hash, input.slots))
}

/// The box of the cooked mesh `id`, in its own space, read with what its slots name ([`MeshSlots`]).
pub(crate) fn mesh_bounds<'a>(
    id: AssetId,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<sapphire_zone::Bounds, ProbeCookError> {
    let (path, key, hash, slots) = cooked_mesh_slots(id, &input)?;
    let [min, max] = slots.material_ids(path, key, hash)?.bounds;
    Ok(sapphire_zone::Bounds { min, max })
}

fn read_mesh(path: &Path) -> Result<Mesh, ProbeCookError> {
    mesh_of(path, &read_cooked(path)?)
}

/// The cooked file at `path`.
fn read_cooked(path: &Path) -> Result<Vec<u8>, ProbeCookError> {
    std::fs::read(path).map_err(|source| ProbeCookError::Read { path: path.to_owned(), source })
}

/// The cooked mesh `bytes`, read from `path`.
fn mesh_of(path: &Path, bytes: &[u8]) -> Result<Mesh, ProbeCookError> {
    let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::new();
    aligned.extend_from_slice(bytes);
    Mesh::from_cooked(&aligned).map_err(|source| ProbeCookError::Mesh { path: path.to_owned(), source })
}

/// The material assets a mesh's slots name, and its bounds.
fn material_ids(mesh: &Mesh) -> MaterialIds {
    let all = mesh
        .materials
        .iter()
        .filter_map(|slot| match slot.material {
            SlotMaterial::Asset(id) => Some(id),
            SlotMaterial::Embedded(_) => None,
        })
        .collect();
    let mut field = Vec::new();
    if !mesh.streams.foliage.is_empty() && mesh.skin.is_none() && mesh.morph_targets.is_empty() {
        for submesh in &mesh.lods[0].submeshes {
            if submesh.index_count > 0
                && let Some(slot) = mesh.materials.get(submesh.material as usize)
                && let SlotMaterial::Asset(id) = slot.material
            {
                field.push(id);
            }
        }
    }
    let sapphire_assets::mesh::Bounds { min, max } = mesh.streams.bounds;
    MaterialIds { all, field, bounds: [min, max] }
}

/// The world-space triangles of every mesh, LOD0, with their slots' materials and their
/// cutouts, but those of slots the bake leaves out (`bake_material`: fog cards, and foliage
/// nothing of which is drawn). A mirrored mesh's triangles keep facing out.
pub fn scene<'a>(
    placed: &[PlacedMesh],
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<BakeScene, ProbeCookError> {
    let mut scene = BakeScene::default();
    // Material assets met so far, each with its index in the scene's materials (none: left out).
    let mut known: Vec<(AssetId, Option<u32>)> = Vec::new();
    let mut means = BTreeMap::new();
    for &PlacedMesh { mesh, rotation, translation, scale } in placed {
        let (path, _) = cooked_mesh(mesh, input)?;
        let mesh = read_mesh(path)?;
        let unscaled = scale == Vec3::ONE;
        let vertices: Vec<(Vec3, Vec3, Vec2)> = (0..mesh.streams.len())
            .filter_map(|index| mesh.streams.vertex(index))
            .map(|vertex| {
                // Turned through `det`, as glam's `Quat * Vec3` may take a SIMD path of its own.
                let position = det::quat_rotate(rotation, Vec3::from(vertex.position) * scale) + translation;
                // A normal goes through the inverse transpose: the inverse scale, then the turn.
                let normal = if unscaled {
                    det::quat_rotate(rotation, Vec3::from(vertex.normal))
                } else {
                    det::quat_rotate(rotation, Vec3::from(vertex.normal) / scale).normalize_or_zero()
                };
                (position, normal, Vec2::from(vertex.uv))
            })
            .collect();
        let mirrored = scale.x * scale.y * scale.z < 0.0;
        let mut slots = Vec::with_capacity(mesh.materials.len());
        for slot in &mesh.materials {
            let material = match &slot.material {
                SlotMaterial::Asset(id) => match known.iter().find(|(known, _)| known == id) {
                    Some(&(_, index)) => {
                        slots.push(index);
                        continue;
                    }
                    None => bake_material(*id, &slot.name, input, &mut means)?,
                },
                // The importer's own materials: a mid grey, but for a fog card.
                SlotMaterial::Embedded(material) => {
                    (material.family != MaterialFamily::FogCard).then(|| (BakeMaterial::default(), None))
                }
            };
            let index = material.map(|(mut material, cutout)| {
                if let Some(cutout) = cutout {
                    material.cutout = Some(scene.cutouts.len() as u32);
                    scene.cutouts.push(cutout);
                }
                scene.materials.push(material);
                (scene.materials.len() - 1) as u32
            });
            if let SlotMaterial::Asset(id) = slot.material {
                known.push((id, index));
            }
            slots.push(index);
        }
        let lod = &mesh.lods[0];
        for submesh in &lod.submeshes {
            // A slot past the mesh's own takes the bake's default material, as the renderer's.
            let material = match slots.get(submesh.material as usize) {
                Some(&Some(index)) => index,
                Some(None) => continue,
                None => u32::MAX,
            };
            let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
            for triangle in mesh.indices[range].as_chunks::<3>().0 {
                let order = if mirrored { [0, 2, 1] } else { [0, 1, 2] };
                let corners = order.map(|corner| vertices[triangle[corner] as usize]);
                scene.triangles.push(BakeTriangle {
                    positions: corners.map(|(position, ..)| position),
                    normals: corners.map(|(_, normal, _)| normal),
                    uvs: corners.map(|(.., uv)| uv),
                    material,
                });
            }
        }
    }
    Ok(scene)
}

/// A material document's light response, as the bake sees it, with where it is cut out, or
/// `None` for a material the bake leaves out: fog cards (M1 W3), transparent fog that neither
/// occludes the sky nor bounces light, and foliage nothing of which is drawn. A material asset
/// the input doesn't have is a mid grey, and a merged one, bound to `slot`, is its members' ([`merged_material`]).
fn bake_material<'a>(
    id: AssetId,
    slot: &str,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
    means: &mut BTreeMap<AssetId, Vec3>,
) -> Result<Option<(BakeMaterial, Option<Cutout>)>, ProbeCookError> {
    let Some(source) = input(id) else {
        return Ok(Some((BakeMaterial::default(), None)));
    };
    if let Some(mesh) = source.settings.mesh() {
        return Ok(Some((merged_material(slot, mesh, input, means)?, None)));
    }
    let (files, source) = (source.files, source.source);
    let bytes = files
        .bytes(source)
        .map_err(|error| ProbeCookError::Read { path: source.to_owned(), source: error })?;
    let text = String::from_utf8_lossy(&bytes);
    let document = AnyMaterialDocument::from_ron(&text)
        .map_err(|error| ProbeCookError::Material { path: source.to_owned(), source: Box::new(error) })?;
    Ok(match document {
        AnyMaterialDocument::Environment(material) => {
            let base = Vec3::from_slice(&material.base_color[..3]);
            let emission = Vec3::from(material.emission);
            let material = BakeMaterial {
                albedo: base * mean_color(material.base_color_map, input, means)?,
                emission: emission * mean_color(material.emission_map, input, means)?,
                emission_steady: material.emission_steady,
                wrap: material.wrap,
                shadow_tint: Vec3::from(material.shadow_tint),
                ..BakeMaterial::default()
            };
            Some((material, None))
        }
        AnyMaterialDocument::AnimeCharacter(material) => {
            let base = Vec3::from_slice(&material.base_color[..3]);
            let albedo = base * mean_color(material.base_color_map, input, means)?;
            Some((BakeMaterial { albedo, ..BakeMaterial::default() }, None))
        }
        AnyMaterialDocument::Foliage(material) => foliage_material(&material, input)?,
        AnyMaterialDocument::Sky(_) => Some((BakeMaterial::default(), None)),
        AnyMaterialDocument::FogCard(_) | AnyMaterialDocument::Water(_) => None,
        // Terrain draws through its own patches, never on a mesh, so a mesh naming it draws nothing.
        AnyMaterialDocument::Terrain(_) => None,
    })
}

/// The merged material (M5 L15) of the group `group` of the mesh whose sidecar is `mesh`, as the bake sees it. It's a
/// sub-asset of the mesh, with no document to read, so it's its members', which differ in their maps alone, in the
/// mean of their colors: the atlas gives each a tile of one size.
fn merged_material<'a>(
    group: &str,
    mesh: &MeshSettings,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
    means: &mut BTreeMap<AssetId, Vec3>,
) -> Result<BakeMaterial, ProbeCookError> {
    let merge = mesh.merge.iter().find(|merge| merge.name == group);
    let slots: &[String] = merge.map_or(&[], |merge| &merge.slots);
    let mut members = Vec::with_capacity(slots.len());
    for slot in slots {
        let Some(&id) = mesh.materials.get(slot) else { continue };
        members.extend(bake_material(id, slot, input, means)?.map(|(material, _)| material));
    }
    let Some(&first) = members.first() else { return Ok(BakeMaterial::default()) };
    let albedo = members.iter().map(|member| member.albedo).sum::<Vec3>() / members.len() as f32;
    Ok(BakeMaterial { albedo, ..first })
}

/// A foliage material (M1 W6) as the bake sees it: its leaves' mean color through the middle of
/// its color gradient, its wrap and shadow tint, and when alpha-tested two-sided and cut out
/// where its cards are clear (their map's alpha times the base color's against the cutoff), so
/// a card's leaves hide the sky and bounce light and its holes don't. `None` when nothing of it
/// is drawn.
fn foliage_material<'a>(
    material: &FoliageMaterial,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Option<(BakeMaterial, Option<Cutout>)>, ProbeCookError> {
    let gradient = 0.5 * (Vec3::from(material.gradient.root) + Vec3::from(material.gradient.tip));
    let tested = material.alpha_cutoff > 0.0;
    let lit = |albedo: Vec3| BakeMaterial {
        albedo: Vec3::from_slice(&material.base_color[..3]) * gradient * albedo,
        wrap: material.wrap,
        shadow_tint: Vec3::from(material.shadow_tint),
        two_sided: tested,
        ..BakeMaterial::default()
    };
    let alpha = material.base_color[3];
    let Some(map) = color_map(material.base_color_map, input, None)? else {
        // Without a map the base color's alpha covers every point or none.
        return Ok((!tested || alpha >= material.alpha_cutoff).then(|| (lit(Vec3::ONE), None)));
    };
    if !tested {
        return Ok(Some((lit(map.mean(|_| true)), None)));
    }
    let coverage: Vec<f32> = map.alpha.iter().map(|&texel| texel * alpha).collect();
    if coverage.iter().all(|&texel| texel < material.alpha_cutoff) {
        return Ok(None);
    }
    let albedo = map.mean(|texel| coverage[texel] >= material.alpha_cutoff);
    let cutout = Cutout { width: map.width, height: map.height, coverage, cutoff: material.alpha_cutoff };
    Ok(Some((lit(albedo), Some(cutout))))
}

/// A cooked mesh's LOD0 as a tree's impostor atlas sees it (M6 W16, `bake::foliage::impostor`): its triangles
/// in object space with their volume normals, texture coordinates, vertex AO and gradient coordinates, the
/// frame around its bounds, and each foliage material its slots name, cut out where its cards are clear.
/// Slots of other families, or that nothing reads, draw nothing in an impostor.
pub(crate) fn impostor_scene<'a>(
    mesh: AssetId,
    cook: Cook,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<(ImpostorScene, Frame), ProbeCookError> {
    let (path, _) = cooked_mesh(mesh, input)?;
    let mesh = read_mesh(path)?;
    let mut scene = ImpostorScene::default();
    let mut maps = BTreeMap::new();
    let mut slots = Vec::with_capacity(mesh.materials.len());
    for slot in &mesh.materials {
        let material = match slot.material {
            SlotMaterial::Asset(id) => impostor_material(id, input, cook, &mut maps)?,
            SlotMaterial::Embedded(_) => None,
        };
        slots.push(material.map(|material| {
            scene.materials.push(material);
            (scene.materials.len() - 1) as u32
        }));
    }
    let vertices: Vec<_> = (0..mesh.streams.len())
        .filter_map(|index| Some((mesh.streams.vertex(index)?, mesh.streams.foliage_vertex(index))))
        .map(|(vertex, foliage)| {
            let gradient = foliage.map_or(0.0, |foliage| foliage.gradient);
            let ao = f32::from(vertex.color[0]) / 255.0;
            (
                Vec3::from(vertex.position),
                Vec3::from(vertex.normal),
                Vec2::from(vertex.uv),
                Vec2::new(ao, gradient),
            )
        })
        .collect();
    for submesh in &mesh.lods[0].submeshes {
        let Some(&Some(material)) = slots.get(submesh.material as usize) else { continue };
        let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
        for triangle in mesh.indices[range].as_chunks::<3>().0 {
            let corners = triangle.map(|corner| vertices[corner as usize]);
            scene.triangles.push(ImpostorTriangle {
                positions: corners.map(|(position, ..)| position),
                normals: corners.map(|(_, normal, ..)| normal),
                uvs: corners.map(|(_, _, uv, _)| uv),
                shape: corners.map(|(.., shape)| shape),
                material,
            });
        }
    }
    let bounds = mesh.streams.bounds;
    Ok((scene, Frame::around(Vec3::from(bounds.min), Vec3::from(bounds.max))))
}

/// A foliage material as an impostor's atlas reads it (M6 W16), with its base color map's texels where it has
/// one that is an image or procedural surface; `None` for a material of another family, or one the input doesn't have.
///
/// It bakes untinted: a plant's palette tint (M6 G4b) multiplies the atlas's albedo in `fs_foliage_impostor` as it
/// does its last level's, so the bake never reads the palettes.
fn impostor_material<'a>(
    id: AssetId,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
    cook: Cook,
    maps: &mut BTreeMap<AssetId, Option<ImpostorMap>>,
) -> Result<Option<ImpostorMaterial>, ProbeCookError> {
    let Some(material) = foliage_document(id, input)? else { return Ok(None) };
    let map = if let Some(id) = material.base_color_map {
        let map = match maps.entry(id) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(entry) => {
                entry.insert(color_map(Some(id), input, Some(cook))?.map(|map| ImpostorMap {
                    width: map.width,
                    height: map.height,
                    texels: map.color.into_iter().zip(map.alpha).map(|([r, g, b], a)| [r, g, b, a]).collect(),
                }))
            }
        };
        map.clone()
    } else {
        None
    };
    let [r, g, b] = material.gradient.root;
    Ok(Some(ImpostorMaterial {
        base_color: Vec4::from(material.base_color),
        gradient_root: Vec4::new(r, g, b, material.canopy_occlusion),
        gradient_tip: Vec3::from(material.gradient.tip),
        map,
        alpha_cutoff: material.alpha_cutoff,
    }))
}

/// The foliage material document of material `id`, read from its source; `None` for another family's, or one the
/// input doesn't have or a merged one (M5 L15), whose source is its mesh's.
fn foliage_document<'a>(
    id: AssetId,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Option<FoliageMaterial>, ProbeCookError> {
    let Some(source) = input(id).filter(|source| source.settings.mesh().is_none()) else {
        return Ok(None);
    };
    let (files, source) = (source.files, source.source);
    let bytes = files
        .bytes(source)
        .map_err(|error| ProbeCookError::Read { path: source.to_owned(), source: error })?;
    let text = String::from_utf8_lossy(&bytes);
    let document = AnyMaterialDocument::from_ron(&text)
        .map_err(|error| ProbeCookError::Material { path: source.to_owned(), source: Box::new(error) })?;
    let AnyMaterialDocument::Foliage(material) = document else { return Ok(None) };
    Ok(Some(material))
}

/// Each of `mesh`'s material slots' palettes' names (M6 G4b), in slot order, read from their foliage materials'
/// documents: what a foliage document's kind naming a palette of `mesh` resolves it against, slot by slot
/// (`sapphire_zone::FoliageDocument::cook`). A slot of another family, or embedded, holds none.
pub(crate) fn foliage_palettes<'a>(
    mesh: AssetId,
    input: impl Fn(AssetId) -> Option<ProbeInput<'a>>,
) -> Result<Vec<Vec<String>>, ProbeCookError> {
    let (path, _) = cooked_mesh(mesh, &input)?;
    let mut palettes = Vec::new();
    for slot in &read_mesh(path)?.materials {
        let names = match slot.material {
            SlotMaterial::Asset(id) => foliage_document(id, &input)?
                .map(|material| material.palette_names().map(str::to_owned).collect())
                .unwrap_or_default(),
            SlotMaterial::Embedded(_) => Vec::new(),
        };
        palettes.push(names);
    }
    Ok(palettes)
}

/// A color map's texels as the bake reads them: linear color, and alpha.
struct ColorMap {
    width: u32,
    height: u32,
    color: Vec<[f32; 3]>,
    alpha: Vec<f32>,
}

impl ColorMap {
    /// The mean color of the texels `take` picks by index, or white if it picks none.
    fn mean(&self, take: impl Fn(usize) -> bool) -> Vec3 {
        let mut sum = [0.0f64; 3];
        let mut count = 0u32;
        for (_, texel) in self.color.iter().enumerate().filter(|&(index, _)| take(index)) {
            for (s, &c) in sum.iter_mut().zip(texel) {
                *s += f64::from(c);
            }
            count += 1;
        }
        if count == 0 {
            return Vec3::ONE;
        }
        Vec3::from(sum.map(|s| (s / f64::from(count)) as f32))
    }
}

/// Shared maps contribute one linear mean to the whole scene.
fn mean_color<'a>(
    map: Option<AssetId>,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
    means: &mut BTreeMap<AssetId, Vec3>,
) -> Result<Vec3, ProbeCookError> {
    let Some(id) = map else { return Ok(Vec3::ONE) };
    match means.entry(id) {
        Entry::Occupied(known) => Ok(*known.get()),
        Entry::Vacant(entry) => {
            let mean = color_map(map, input, None)?.map_or(Vec3::ONE, |map| map.mean(|_| true));
            Ok(*entry.insert(mean))
        }
    }
}

/// A map's linear texels. A lighting bake only needs a representative mean of a procedural
/// surface (as for terrain). An impostor samples at UVs and needs the cook's actual top level.
fn color_map<'a>(
    map: Option<AssetId>,
    input: &impl Fn(AssetId) -> Option<ProbeInput<'a>>,
    impostor: Option<Cook>,
) -> Result<Option<ColorMap>, ProbeCookError> {
    let Some(texture) = map.and_then(input) else {
        return Ok(None);
    };
    let path = texture.source;
    let bytes =
        || texture.files.bytes(path).map_err(|source| ProbeCookError::Read { path: path.to_owned(), source });
    let error = |source| ProbeCookError::Image { path: path.to_owned(), source: Box::new(source) };
    let (image, peak) = match texture.settings {
        ImportSettings::Texture(settings) => {
            (texture::import(path, &bytes()?, settings).map_err(error)?, settings.class.peak())
        }
        ImportSettings::ProceduralTexture(settings)
            if settings.map == crate::procedural::SurfaceMap::Color =>
        {
            let mut surface = crate::procedural::ProceduralTexture::read(&bytes()?).map_err(|source| {
                ProbeCookError::Procedural { path: path.to_owned(), source: Box::new(source) }
            })?;
            if impostor.is_none() {
                surface.size = surface.size.min(128);
            }
            let mut image = surface.rasterize(settings.map);
            if let Some(cook) = impostor {
                use crate::texture::mips::{Level, MipFilter, downsample};
                let (width, height) =
                    texture::cooked_size(&settings.texture(), cook, image.width, image.height)
                        .map_err(error)?;
                if width != image.width {
                    let level = Level { width: image.width, height: image.height, pixels: image.pixels };
                    image.pixels = downsample(&level, width, height, MipFilter::Color).pixels;
                    image.width = width;
                    image.height = height;
                }
            }
            (image, 1.0)
        }
        _ => return Ok(None),
    };
    let mut color = Vec::with_capacity(image.pixels.len());
    let mut alpha = Vec::with_capacity(image.pixels.len());
    for [r, g, b, a] in image.pixels {
        color.push([r, g, b].map(|channel| channel.clamp(0.0, peak)));
        alpha.push(a.clamp(0.0, 1.0));
    }
    Ok(Some(ColorMap { width: image.width, height: image.height, color, alpha }))
}
