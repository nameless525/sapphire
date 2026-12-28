//! GPU-friendly vertex and triangle order, and the LOD chain (spec §5.27), with
//! meshoptimizer.
//!
//! [`optimize`] runs after the outline bake, once per cook:
//!
//! 1. **Submeshes merge by material**, so each material is one draw.
//! 2. **The LOD chain** ([`LodSettings`]): each level simplifies the last one kept, submesh by
//!    submesh, with meshoptimizer's attribute-aware simplifier. It is deformation-aware (the
//!    review's AP-005), since the mobile cook draws a simplified level as its LOD0:
//!    - **Attributes** weigh in beside positions: normals, because the two-tone light split is
//!      a hard threshold on them, and a skinned mesh's positions in two test poses (every joint
//!      turned 45° from its parent, about X and about Z), so a level keeps the shape of bent
//!      joints as well as of the rest pose: where the weights change, and the blend's curve
//!      between. Vertex color doesn't weigh in: at a normal's weight it cost the far mountains a
//!      tenth more triangles on phones, so a painted spot off every morph can still simplify
//!      away.
//!    - **Locks:** every vertex a morph target moves never moves, and neither do its
//!      neighbors, so every triangle a target deforms stays LOD0's own at every level and the
//!      rest of the mesh doesn't deform: at any weight a level strays from LOD0 only as far as
//!      at rest. Vertices that two submeshes share (a material seam) are locked, so simplifying
//!      the submeshes independently can't open cracks between them. A sidecar's `lock_border`
//!      locks the mesh's open border as well, for a mesh cut from a larger surface whose edges
//!      must meet its neighbors' at every level (X1's far mountains, cut into sectors), and a
//!      caller can pin vertices of its own ([`optimize_pinned`]): a zone's cells lock every vertex
//!      on a line of their grid, where a piece of the next cell meets them (`zone`, M5 D6).
//!    - **Seams** where a vertex is split (hard normals, texture seams, material IDs) collapse
//!      only along themselves, so both sides stay sealed: meshoptimizer's own rule.
//!
//!    A level stops at its triangle target or its error budget, whichever comes first, and is
//!    dropped if it saves less than [`MIN_LOD_REDUCTION`] of the last kept level's triangles,
//!    or has none left. **A tree's levels are its foliage bake's** (M6 G3,
//!    [`crate::bake::foliage`]): a mesh that comes with levels after LOD0 keeps
//!    them as they are, each merged by material, and its sidecar names none; so does a mesh whose sidecar
//!    asks for the levels modelled in its source (`lods: (authored: true)`, M6 C14,
//!    [`crate::authored_levels`]); a canopy proxy
//!    ([`ImportedMesh::proxy`]) is kept beside them. Since each level simplifies the one before, every LOD's vertices are a
//!    subset of the previous LOD's, and its error is the sum of the steps: an upper bound on
//!    its distance from LOD0. meshoptimizer's error estimate includes the weighted attributes'
//!    deviation, so the errors (and the budgets they are held to) are conservative as
//!    distances. A part that simplifies away (a speck smaller than the budget) still counts
//!    toward its level's error.
//! 3. **The cook picks its levels.** The mobile cook drops the first
//!    [`LodSettings::mobile_skip`] levels, so its LOD0 is lower-detail and it has fewer LODs.
//! 4. **Triangles are reordered** in every LOD for the post-transform vertex cache, then for
//!    overdraw, allowing the cache 5% worse use (meshoptimizer's recommendation).
//! 5. **Vertices are reordered** in the order the coarsest LOD first uses them, then the next
//!    finer one, and so on, so every LOD reads a prefix of the vertex streams (see the cooked
//!    format) and fetches within it are close to sequential; a canopy proxy's come first of all,
//!    since every level's shadow draws it. The price is some locality for
//!    LOD0, whose own vertices follow the coarser LODs'. Vertices no kept LOD uses are
//!    dropped; skin weights, morph deltas and foliage data follow the reorder.
//!
//! Every step is deterministic, so a cook of the same input writes the same bytes.

use std::collections::HashMap;

use glam::{Mat3, Mat4, Vec3};
use meshopt::{SimplifyOptions, VertexDataAdapter};
use sapphire_assets::mesh::{Lod, Submesh};
use sapphire_math::det;
use serde::{Deserialize, Serialize};

use crate::bake;
use crate::cook::Cook;
use crate::mesh::{ImportedMesh, ImportedSkin};

/// A level must cut the triangle count by at least this fraction of the last kept level's,
/// or it is dropped: a smaller saving isn't worth a LOD switch.
pub const MIN_LOD_REDUCTION: f32 = 0.1;

/// meshoptimizer's overdraw optimizer may make vertex-cache use this much worse.
const OVERDRAW_THRESHOLD: f32 = 1.05;

/// Weight of each normal component in the simplifier's error, relative to position error as a
/// fraction of the mesh's extent. meshoptimizer's guidance for normals is 0.5–1.
const NORMAL_WEIGHT: f32 = 0.5;

/// How far each joint turns from its parent in the test poses a skinned mesh simplifies in
/// (radians). A level's error bounds how far its surface strays from LOD0's in them, so it
/// holds bends up to about this much within its budget; sharper ones stray further, about as
/// the bends' chords (`2 sin(θ / 2)`) grow.
const POSE_ANGLE: f32 = std::f32::consts::FRAC_PI_4;

/// The axes the test poses turn every joint about, one pose each: limbs along Y (legs, spine,
/// hair) bend both ways, and limbs along X (arms in a T pose) bend and twist.
const POSE_AXES: [Vec3; 2] = [Vec3::X, Vec3::Z];

/// Weight of each coordinate of a vertex's position in a test pose, as a fraction of the
/// extent as position error's is, over the mesh's typical vertex spacing ([`spacing`]): a
/// pose's surface then counts as the rest surface does.
const POSE_WEIGHT: f32 = 1.0;

/// LOD generation settings, part of a mesh's import settings
/// ([`MeshSettings`](crate::meta::MeshSettings)). Loading checks them as [`Self::new`] does,
/// and a sidecar may leave any of them out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "LodFields")]
pub struct LodSettings {
    levels: Vec<LodLevel>,
    mobile_skip: u32,
    /// Written only when set, so sidecars without it read and write as they did.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    lock_border: bool,
    /// The levels are the source's own (M6 C14, [`crate::authored_levels`]): nodes named `<mesh>_LOD<n>`, or an
    /// FBX level group's children, cook as they were modelled, and the simplifier makes none. `levels` is then
    /// empty and `mobile_skip` drops authored levels. Written only when set, so sidecars without it read, write
    /// and key their cooks as they did.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    authored: bool,
}

/// One simplified level of the chain.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct LodLevel {
    /// The triangle count to aim for, as a fraction of LOD0's, in (0, 1).
    pub triangle_ratio: f32,
    /// The most the level may deviate from LOD0, accumulated over the chain, as a fraction of
    /// the mesh's extent (the longest side of its bounds).
    pub max_error: f32,
}

/// The mobile cook drops this many levels unless a sidecar says otherwise, or has fewer.
const DEFAULT_MOBILE_SKIP: u32 = 1;

/// [`LodSettings`] as written, before it is checked.
#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct LodFields {
    /// Left out: the default chain, or none for authored levels.
    levels: Option<Vec<LodLevel>>,
    /// Left out: [`DEFAULT_MOBILE_SKIP`], or every level if there are fewer, so `levels: []`
    /// alone turns LODs off on both cooks.
    mobile_skip: Option<u32>,
    lock_border: bool,
    authored: bool,
}

impl TryFrom<LodFields> for LodSettings {
    type Error = &'static str;

    fn try_from(fields: LodFields) -> Result<Self, Self::Error> {
        if fields.authored {
            if fields.levels.is_some_and(|levels| !levels.is_empty()) || fields.lock_border {
                return Err(
                    "authored LODs (`authored: true`) are the source's own: the simplifier's `levels` and \
                            `lock_border` don't apply, so leave them out",
                );
            }
            return Ok(Self::authored(fields.mobile_skip.unwrap_or(DEFAULT_MOBILE_SKIP)));
        }
        let fields_levels = fields.levels.unwrap_or_else(|| LodSettings::default().levels);
        let levels = u32::try_from(fields_levels.len()).unwrap_or(u32::MAX);
        let mobile_skip = fields.mobile_skip.unwrap_or(DEFAULT_MOBILE_SKIP.min(levels));
        let settings =
            Self::new(fields_levels, mobile_skip).map(|settings| settings.lock_border(fields.lock_border));
        settings.ok_or(
            "LOD triangle_ratio must be in (0, 1) and decrease level by level, max_error must be \
             finite, at least 0 and never decrease, and mobile_skip can't exceed the levels",
        )
    }
}

impl Default for LodSettings {
    /// Three levels at ½, ¼ and ⅛ of the triangles, within 0.2%, 1% and 3% of the extent (4 mm,
    /// 2 cm and 6 cm on a 2 m character), and a mobile cook that starts at the first.
    fn default() -> Self {
        let level = |triangle_ratio, max_error| LodLevel { triangle_ratio, max_error };
        Self {
            levels: vec![level(0.5, 0.002), level(0.25, 0.01), level(0.125, 0.03)],
            mobile_skip: DEFAULT_MOBILE_SKIP,
            lock_border: false,
            authored: false,
        }
    }
}

impl LodSettings {
    /// Settings with these levels, after LOD0, and the number the mobile cook drops. Returns
    /// `None` unless every ratio is in (0, 1) and below the previous level's, every error is
    /// finite, at least 0 and at least the previous level's, and `mobile_skip` is at most the
    /// number of levels.
    pub fn new(levels: Vec<LodLevel>, mobile_skip: u32) -> Option<Self> {
        let mut previous = LodLevel { triangle_ratio: 1.0, max_error: 0.0 };
        for &level in &levels {
            let ratio_ok = level.triangle_ratio > 0.0 && level.triangle_ratio < previous.triangle_ratio;
            let error_ok = level.max_error.is_finite() && level.max_error >= previous.max_error;
            if !(ratio_ok && error_ok) {
                return None;
            }
            previous = level;
        }
        (mobile_skip as usize <= levels.len()).then_some(Self {
            levels,
            mobile_skip,
            lock_border: false,
            authored: false,
        })
    }

    /// No LODs: LOD0 alone, on both cooks.
    pub fn none() -> Self {
        Self { levels: Vec::new(), mobile_skip: 0, lock_border: false, authored: false }
    }

    /// The source's own levels (M6 C14, [`crate::authored_levels`]), of which the mobile cook drops the first
    /// `mobile_skip` (never the last).
    pub fn authored(mobile_skip: u32) -> Self {
        Self { levels: Vec::new(), mobile_skip, lock_border: false, authored: true }
    }

    /// Whether the levels are the source's own rather than the simplifier's ([`Self::authored`]).
    pub fn is_authored(&self) -> bool {
        self.authored
    }

    /// These settings with the mesh's open border locked at every level (`lock`) or free to
    /// simplify along itself (the default).
    pub fn lock_border(self, lock: bool) -> Self {
        Self { lock_border: lock, ..self }
    }

    /// Whether every level keeps the mesh's open border where it is.
    pub fn locks_border(&self) -> bool {
        self.lock_border
    }

    pub fn levels(&self) -> &[LodLevel] {
        &self.levels
    }

    /// Levels the mobile cook drops from the top of the chain.
    pub fn mobile_skip(&self) -> u32 {
        self.mobile_skip
    }
}

/// One submesh of a level being built.
#[derive(Clone, Debug)]
struct Part {
    material: u32,
    /// Its submesh's place in LOD0, which [`far_chain`] keeps its state by, since a level may drop a part.
    source: usize,
    /// LOD0's index count, which triangle ratios are relative to.
    lod0_indices: usize,
    indices: Vec<u32>,
    /// Accumulated relative error.
    error: f32,
    /// The simplifier's attribute weights for this part ([`attribute_weights`]).
    weights: Vec<f32>,
}

/// One level of the chain: its parts, the largest of their errors, and which of the settings' levels it
/// is (0 for LOD0, `n` for `levels[n - 1]`).
#[derive(Clone, Debug)]
struct Level {
    parts: Vec<Part>,
    error: f32,
    setting: usize,
}

impl Level {
    fn index_count(&self) -> usize {
        self.parts.iter().map(|part| part.indices.len()).sum()
    }

    /// How many vertices its triangles use.
    fn vertex_count(&self) -> usize {
        let mut used: Vec<u32> = self.parts.iter().flat_map(|part| part.indices.iter().copied()).collect();
        used.sort_unstable();
        used.dedup();
        used.len()
    }
}

/// Optimizes `mesh` (LOD0 only, as imported and baked) for `cook`, as the
/// [module docs](self) describe. `seam_tolerance` is the distance within which vertices of two
/// submeshes count as one seam (the outline weld tolerance).
pub fn optimize(mesh: &mut ImportedMesh, settings: &LodSettings, seam_tolerance: f32, cook: Cook) {
    optimize_pinned(mesh, settings, seam_tolerance, &[], cook);
}

/// [`optimize`], with every vertex `pinned` marks (one flag a vertex, or none at all) locked at every
/// level, as a seam's are: it stays where it is, bit for bit, in every level that keeps its triangles.
pub fn optimize_pinned(
    mesh: &mut ImportedMesh,
    settings: &LodSettings,
    seam_tolerance: f32,
    pinned: &[bool],
    cook: Cook,
) {
    let skip = match cook {
        Cook::Desktop => 0,
        Cook::Mobile => settings.mobile_skip as usize,
    };
    optimize_skipping(mesh, settings, seam_tolerance, pinned, skip, Far::Near);
}

/// A far cell's proxy's chain (M6 J7b, `zone`'s far cells' proxies), with LOD0 dropped, so the finest level is
/// the chain's first on the desktop cook, and the mobile cook drops `mobile_skip` more (the private `far_chain`
/// says how it simplifies).
pub fn optimize_far(
    mesh: &mut ImportedMesh,
    settings: &LodSettings,
    seam_tolerance: f32,
    pinned: &[bool],
    cook: Cook,
) {
    let skip = match cook {
        Cook::Desktop => 1,
        Cook::Mobile => 1 + settings.mobile_skip as usize,
    };
    optimize_skipping(mesh, settings, seam_tolerance, pinned, skip, Far::Far);
}

/// Whether a chain is a far proxy's ([`optimize_far`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Far {
    Near,
    Far,
}

/// [`optimize_pinned`], with the chain's first `skip` levels dropped, LOD0 first (never its last).
fn optimize_skipping(
    mesh: &mut ImportedMesh,
    settings: &LodSettings,
    seam_tolerance: f32,
    pinned: &[bool],
    skip: usize,
    far: Far,
) {
    let baked = take_baked(mesh);
    debug_assert!(pinned.is_empty() || pinned.len() == mesh.vertices.len(), "a flag a vertex, or none");
    debug_assert!(
        baked.levels.is_empty() || (settings.levels.is_empty() && far == Far::Near),
        "a mesh's chain is its foliage bake's or its settings', never both"
    );
    merge_by_material(mesh);
    let positions: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.position).collect();
    let adapter = VertexDataAdapter::new(bytemuck::cast_slice(&positions), size_of::<[f32; 3]>(), 0)
        .expect("tightly packed positions");
    let scale = meshopt::simplify_scale(&adapter);
    let mut chain = match far {
        Far::Near if !baked.levels.is_empty() => baked_chain(mesh, &baked, scale),
        Far::Near => {
            let locks = if settings.levels.is_empty() {
                Vec::new()
            } else {
                let (groups, count) = bake::weld(&mesh.vertices, seam_tolerance);
                lock_causes(mesh, &groups, count, pinned).any()
            };
            let border =
                if settings.lock_border { SimplifyOptions::LockBorder } else { SimplifyOptions::None };
            lod_chain(mesh, settings, &locks, border, &adapter)
        }
        Far::Far => far_chain(mesh, settings, pinned, &adapter),
    };
    chain.drain(..skip.min(chain.len() - 1));
    for part in chain.iter_mut().flat_map(|level| &mut level.parts) {
        meshopt::optimize_vertex_cache_in_place(&mut part.indices, positions.len());
        meshopt::optimize_overdraw_in_place(&mut part.indices, &adapter, OVERDRAW_THRESHOLD);
    }
    let mut proxy = baked.proxy;
    if let Some(proxy) = &mut proxy {
        meshopt::optimize_vertex_cache_in_place(&mut proxy.indices, positions.len());
    }
    reorder_vertices(mesh, &chain, proxy.as_ref(), scale);
}

/// A baked level: its error in meters, and its submeshes' materials and triangles.
type BakedLevel = (f32, Vec<(u32, Vec<u32>)>);

/// The levels after LOD0 and the canopy proxy a foliage bake built into a mesh (M6 G3).
#[derive(Default)]
struct Baked {
    levels: Vec<BakedLevel>,
    proxy: Option<Part>,
}

/// Takes the levels after LOD0 and the proxy out of `mesh` (see [`Baked`]), leaving LOD0 alone, as
/// the rest of the optimizer takes it. A mesh without them gives none.
fn take_baked(mesh: &mut ImportedMesh) -> Baked {
    let triangles = |indices: &[u32], submesh: &Submesh| {
        indices[submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize].to_vec()
    };
    let levels = (mesh.lods.drain(1..))
        .map(|lod| {
            let parts = lod.submeshes.iter().map(|s| (s.material, triangles(&mesh.indices, s))).collect();
            (lod.error, parts)
        })
        .collect();
    let proxy = mesh.proxy.take().map(|proxy| {
        let indices = triangles(&mesh.indices, &proxy);
        Part {
            material: proxy.material,
            source: 0,
            lod0_indices: indices.len(),
            indices,
            error: 0.0,
            weights: Vec::new(),
        }
    });
    Baked { levels, proxy }
}

/// LOD0 (merged by material) and the foliage bake's levels after it, each merged by material too,
/// its error relative to the mesh's `scale` as a [`Level`]'s is.
fn baked_chain(mesh: &ImportedMesh, baked: &Baked, scale: f32) -> Vec<Level> {
    let level = |setting: usize, error: f32, submeshes: &[(u32, Vec<u32>)]| Level {
        parts: (0..mesh.materials.len() as u32)
            .filter_map(|material| {
                let indices: Vec<u32> = (submeshes.iter())
                    .filter(|(of, _)| *of == material)
                    .flat_map(|(_, indices)| indices.iter().copied())
                    .collect();
                (!indices.is_empty()).then(|| Part {
                    material,
                    source: material as usize,
                    lod0_indices: indices.len(),
                    indices,
                    error,
                    weights: Vec::new(),
                })
            })
            .collect(),
        error,
        setting,
    };
    let lod0: Vec<(u32, Vec<u32>)> = (mesh.lods[0].submeshes.iter())
        .map(|submesh| {
            let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
            (submesh.material, mesh.indices[range].to_vec())
        })
        .collect();
    let relative = |error: f32| error / scale.max(f32::MIN_POSITIVE);
    std::iter::once(level(0, 0.0, &lod0))
        .chain(
            (1..).zip(&baked.levels).map(|(setting, (error, parts))| level(setting, relative(*error), parts)),
        )
        .collect()
}

/// Rewrites LOD0 with one submesh per material, in material order, each holding that
/// material's triangles in their original order.
fn merge_by_material(mesh: &mut ImportedMesh) {
    let lod0 = &mut mesh.lods[0];
    let mut indices = Vec::with_capacity(mesh.indices.len());
    let mut submeshes = Vec::new();
    for material in 0..mesh.materials.len() as u32 {
        let first_index = indices.len() as u32;
        for submesh in lod0.submeshes.iter().filter(|submesh| submesh.material == material) {
            let range = submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
            indices.extend_from_slice(&mesh.indices[range]);
        }
        let index_count = indices.len() as u32 - first_index;
        if index_count > 0 {
            submeshes.push(Submesh { first_index, index_count, material });
        }
    }
    mesh.indices = indices;
    lod0.submeshes = submeshes;
}

/// LOD0 and every level `settings` keeps, LOD0 first, as index lists into `mesh.vertices`, with the
/// vertices `locks` marks ([`lock_causes`]) held still and the border as `border` says.
fn lod_chain(
    mesh: &ImportedMesh,
    settings: &LodSettings,
    locks: &[bool],
    border: SimplifyOptions,
    adapter: &VertexDataAdapter<'_>,
) -> Vec<Level> {
    let scale = meshopt::simplify_scale(adapter);
    // Coincident geometry has no scale for the relative errors or pose attributes.
    let simplify = !settings.levels.is_empty() && scale.is_finite() && scale > 0.0;
    let poses = if mesh.skin.is_some() { POSE_AXES.len() } else { 0 };
    let lod0 = Level {
        parts: mesh.lods[0]
            .submeshes
            .iter()
            .enumerate()
            .map(|(source, submesh)| {
                let range =
                    submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
                let indices = mesh.indices[range].to_vec();
                Part {
                    material: submesh.material,
                    source,
                    lod0_indices: indices.len(),
                    weights: if !simplify {
                        Vec::new()
                    } else {
                        let spacing = if poses == 0 { 1.0 } else { spacing(mesh, &indices, scale) };
                        attribute_weights(poses, spacing)
                    },
                    indices,
                    error: 0.0,
                }
            })
            .collect(),
        error: 0.0,
        setting: 0,
    };
    let mut chain = vec![lod0];
    if !simplify {
        return chain;
    }
    let attributes = simplifier_attributes(mesh, scale);
    if !attributes.iter().all(|value| value.is_finite()) {
        return chain;
    }
    for (setting, level) in (1..).zip(&settings.levels) {
        let last = chain.last().expect("LOD0 is always there");
        let parts: Vec<Part> = last
            .parts
            .iter()
            .map(|part| {
                let target = (part.lod0_indices as f32 * level.triangle_ratio) as usize / 3 * 3;
                let budget = level.max_error - part.error;
                if part.indices.len() <= target || budget <= 0.0 {
                    return part.clone();
                }
                let mut step_error = 0.0;
                let indices = meshopt::simplify_with_attributes_and_locks(
                    &part.indices,
                    adapter,
                    &attributes,
                    &part.weights,
                    size_of_val(part.weights.as_slice()),
                    locks,
                    target,
                    budget,
                    border,
                    Some(&mut step_error),
                );
                Part {
                    indices,
                    error: part.error + step_error,
                    material: part.material,
                    source: part.source,
                    lod0_indices: part.lod0_indices,
                    weights: part.weights.clone(),
                }
            })
            .collect();
        // Before parts that simplified away are dropped: their error still counts, and so does
        // every earlier level's, so the chain's errors never decrease.
        let error = parts.iter().map(|part| part.error).fold(last.error, f32::max);
        let candidate = Level {
            parts: parts.into_iter().filter(|part| !part.indices.is_empty()).collect(),
            error,
            setting,
        };
        let (count, last_count) = (candidate.index_count(), last.index_count());
        if count > 0 && count as f32 <= (1.0 - MIN_LOD_REDUCTION) * last_count as f32 {
            chain.push(candidate);
        }
    }
    chain
}

/// Exact component keys for proxy welding. A negative zero is the same point or direction.
pub(crate) fn weld_key(vector: [f32; 3]) -> [u32; 3] {
    vector.map(|value| if value == 0.0 { 0 } else { value.to_bits() })
}

/// Every copy of a position shares its first vertex's lock, whichever copy was pinned.
fn far_locks(mesh: &ImportedMesh, pinned: &[bool]) -> (Vec<u32>, Vec<bool>) {
    let mut first: HashMap<[u32; 3], u32> = HashMap::new();
    let welded: Vec<u32> = (0..)
        .zip(&mesh.vertices)
        .map(|(index, vertex)| *first.entry(weld_key(vertex.position)).or_insert(index))
        .collect();
    let mut locks = vec![false; mesh.vertices.len()];
    for (index, _) in pinned.iter().enumerate().filter(|(_, pinned)| **pinned) {
        locks[welded[index] as usize] = true;
    }
    (welded, locks)
}

/// [`lod_chain`] for a far proxy ([`optimize_far`]): each submesh simplifies alone by its shape alone, with
/// meshoptimizer's sloppy simplifier, which clusters the submesh's vertices on a grid by position, welded
/// first (a box's faces, split by their hard normals, joined), with only `pinned` locked; then each corner of a
/// kept triangle takes, of the submesh's vertices at its position, the one whose normal is nearest the
/// triangle's own, so flat faces keep their hard edges. A crack between two submeshes, or along a hard edge, is
/// within the level's error, which the far view, choosing levels by error, allows. Not [`lod_chain`]'s edge
/// collapses: on a merged cell of boxes, ledges and frames, which touch without sharing edges, they held every
/// level near the full detail, whether weighing normals (a box split by its normals simplifies only its faces)
/// or welded (a vertex where parts touch can't move).
fn far_chain(
    mesh: &ImportedMesh,
    settings: &LodSettings,
    pinned: &[bool],
    adapter: &VertexDataAdapter<'_>,
) -> Vec<Level> {
    let scale = meshopt::simplify_scale(adapter);
    let (welded, locks) = far_locks(mesh, pinned);
    let lod0 = Level {
        parts: (mesh.lods[0].submeshes.iter().enumerate())
            .map(|(source, submesh)| {
                let range =
                    submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize;
                let indices = mesh.indices[range].to_vec();
                Part {
                    material: submesh.material,
                    source,
                    lod0_indices: indices.len(),
                    weights: Vec::new(),
                    indices,
                    error: 0.0,
                }
            })
            .collect(),
        error: 0.0,
        setting: 0,
    };
    // Per LOD0 submesh (`Part::source`): the vertices at each welded position, and its last kept level's
    // triangles, welded.
    let copies: Vec<HashMap<u32, Vec<u32>>> = (lod0.parts.iter())
        .map(|part| {
            let mut copies: HashMap<u32, Vec<u32>> = HashMap::new();
            for &index in &part.indices {
                let at = copies.entry(welded[index as usize]).or_default();
                if !at.contains(&index) {
                    at.push(index);
                }
            }
            copies
        })
        .collect();
    let mut kept: Vec<Vec<u32>> = lod0
        .parts
        .iter()
        .map(|part| part.indices.iter().map(|&index| welded[index as usize]).collect())
        .collect();
    let mut chain = vec![lod0];
    for (setting, level) in (1..).zip(&settings.levels) {
        let last = chain.last().expect("LOD0 is always there");
        let mut next = kept.clone();
        let parts: Vec<Part> = (last.parts.iter())
            .map(|part| {
                let source = part.source;
                let target = (part.lod0_indices as f32 * level.triangle_ratio) as usize / 3 * 3;
                let budget = level.max_error - part.error;
                if kept[source].len() <= target || budget <= 0.0 {
                    return part.clone();
                }
                let (simplified, step_error) =
                    sloppy_alone(mesh, &kept[source], &locks, target, budget, scale);
                let indices = split_by_normals(mesh, &simplified, &copies[source]);
                next[source] = simplified;
                Part { indices, error: part.error + step_error, ..part.clone() }
            })
            .collect();
        let error = parts.iter().map(|part| part.error).fold(last.error, f32::max);
        let candidate = Level {
            parts: parts.into_iter().filter(|part| !part.indices.is_empty()).collect(),
            error,
            setting,
        };
        let (count, last_count) = (candidate.index_count(), last.index_count());
        if count > 0 && count as f32 <= (1.0 - MIN_LOD_REDUCTION) * last_count as f32 {
            chain.push(candidate);
            kept = next;
        }
    }
    chain
}

/// meshoptimizer's sloppy simplifier on one submesh's welded triangles `indices` ([`far_chain`]), by `error` of
/// the whole mesh's `scale`, which it returns in too: on the submesh's vertices alone, since a cluster's vertex
/// may be any in the buffer's, and another submesh's has no copy in this one.
fn sloppy_alone(
    mesh: &ImportedMesh,
    indices: &[u32],
    locks: &[bool],
    target: usize,
    error: f32,
    scale: f32,
) -> (Vec<u32>, f32) {
    let mut local: HashMap<u32, u32> = HashMap::new();
    let mut vertices: Vec<u32> = Vec::new();
    let local_indices: Vec<u32> = (indices.iter())
        .map(|&index| {
            *local.entry(index).or_insert_with(|| {
                vertices.push(index);
                vertices.len() as u32 - 1
            })
        })
        .collect();
    let positions: Vec<[f32; 3]> =
        vertices.iter().map(|&index| mesh.vertices[index as usize].position).collect();
    let local_locks: Vec<bool> = vertices.iter().map(|&index| locks[index as usize]).collect();
    let adapter = VertexDataAdapter::new(bytemuck::cast_slice(&positions), size_of::<[f32; 3]>(), 0)
        .expect("tightly packed positions");
    let own = meshopt::simplify_scale(&adapter);
    if own <= 0.0 {
        return (indices.to_vec(), 0.0);
    }
    let mut step_error = 0.0;
    let simplified = meshopt::simplify_sloppy_with_locks(
        &local_indices,
        &adapter,
        &local_locks,
        target,
        (error * scale / own).min(1.0),
        Some(&mut step_error),
    );
    (simplified.iter().map(|&index| vertices[index as usize]).collect(), step_error * own / scale)
}

/// The welded triangles `simplified` in the submesh's own vertices ([`far_chain`]): each corner the vertex of
/// `copies` at its position whose normal is nearest the triangle's, the first of equals.
fn split_by_normals(mesh: &ImportedMesh, simplified: &[u32], copies: &HashMap<u32, Vec<u32>>) -> Vec<u32> {
    let position = |index: u32| Vec3::from(mesh.vertices[index as usize].position);
    let mut indices = Vec::with_capacity(simplified.len());
    for triangle in simplified.as_chunks::<3>().0 {
        let [a, b, c] = triangle.map(position);
        let face = (b - a).cross(c - a).normalize_or_zero();
        for &corner in triangle {
            let at = &copies[&corner];
            let facing = |index: &&u32| face.dot(Vec3::from(mesh.vertices[**index as usize].normal));
            let best = at.iter().fold(
                at[0],
                |best, index| {
                    if facing(&index) > facing(&&best) { *index } else { best }
                },
            );
            indices.push(best);
        }
    }
    indices
}

/// Per vertex, what the simplifier weighs beside its position: its normal and, for a skinned
/// mesh, its position in each test pose ([`POSE_AXES`]) over `scale` (the extent), as positions
/// are measured. [`attribute_weights`] gives their weights.
fn simplifier_attributes(mesh: &ImportedMesh, scale: f32) -> Vec<f32> {
    let poses: Vec<Vec<Vec3>> = match &mesh.skin {
        Some(skin) => POSE_AXES.iter().map(|&axis| posed_positions(mesh, skin, axis, POSE_ANGLE)).collect(),
        None => Vec::new(),
    };
    let mut attributes = Vec::with_capacity((3 + 3 * poses.len()) * mesh.vertices.len());
    for (index, vertex) in mesh.vertices.iter().enumerate() {
        attributes.extend(vertex.normal);
        attributes.extend(poses.iter().flat_map(|pose| (pose[index] / scale).to_array()));
    }
    attributes
}

/// The weights of [`simplifier_attributes`] with `poses` test poses, for a part whose vertices
/// lie `spacing` apart ([`spacing`]).
fn attribute_weights(poses: usize, spacing: f32) -> Vec<f32> {
    let mut weights = vec![NORMAL_WEIGHT; 3];
    weights.extend(std::iter::repeat_n(POSE_WEIGHT / spacing, 3 * poses));
    weights
}

/// How far apart the vertices of the triangles `indices` lie, on average, as a fraction of
/// `scale` (the extent): the square root of the triangles' area round each vertex they use.
/// meshoptimizer weighs an attribute's error by that area (a change of 1 across a region `d`
/// wide counts as a distance of `d`), which suits slopes such as normals. A position in a test
/// pose is a distance itself, so its weight is divided by this: it counts as the distance it
/// strays over a region of LOD0's size, and more over a coarser level's larger ones. 1 for
/// triangles without area.
fn spacing(mesh: &ImportedMesh, indices: &[u32], scale: f32) -> f32 {
    let triangles = indices.as_chunks::<3>().0;
    let area: f32 = triangles
        .iter()
        .map(|triangle| {
            let [a, b, c] = triangle.map(|index| Vec3::from(mesh.vertices[index as usize].position));
            (b - a).cross(c - a).length() / 2.0
        })
        .sum();
    let mut used = indices.to_vec();
    used.sort_unstable();
    used.dedup();
    // Every triangle lies round each of its three corners.
    let spacing = (3.0 * area / used.len() as f32).sqrt() / scale;
    if spacing.is_finite() && spacing > 0.0 { spacing } else { 1.0 }
}

/// Each vertex of `mesh`, skinned by `skin` in a test pose: every joint turned `angle` about
/// `axis` from its parent, round its own pivot. A joint's pivot is where its first palette
/// entry's inverse bind matrix puts it. Joints without an entry (an armature's root) don't
/// turn, so their children turn from the nearest ancestor that does.
fn posed_positions(mesh: &ImportedMesh, skin: &ImportedSkin, axis: Vec3, angle: f32) -> Vec<Vec3> {
    let mut pivots: Vec<Option<Vec3>> = vec![None; skin.joints.len()];
    for bind in &skin.binds {
        let pivot = det::mat4_inverse(&Mat4::from_cols_array_2d(&bind.inverse_bind_matrix)).w_axis.truncate();
        if let Some(first @ None) = pivots.get_mut(usize::from(bind.joint))
            && pivot.is_finite()
        {
            *first = Some(pivot);
        }
    }
    // Per joint, its posed transform in mesh space: `rotation · x + translation`. Parents come
    // first.
    // glam's `Mat3::from_axis_angle`, with the sine and cosine pinned.
    let turn = {
        let (sin, cos) = det::sin_cos(angle);
        let (x, y, z) = axis.into();
        let (xsin, ysin, zsin) = (axis * sin).into();
        let (x2, y2, z2) = (axis * axis).into();
        let omc = 1.0 - cos;
        let (xyomc, xzomc, yzomc) = (x * y * omc, x * z * omc, y * z * omc);
        Mat3::from_cols(
            Vec3::new(x2 * omc + cos, xyomc + zsin, xzomc - ysin),
            Vec3::new(xyomc - zsin, y2 * omc + cos, yzomc + xsin),
            Vec3::new(xzomc + ysin, yzomc - xsin, z2 * omc + cos),
        )
    };
    let mut posed: Vec<(Mat3, Vec3)> = Vec::with_capacity(skin.joints.len());
    for (joint, pivot) in skin.joints.iter().zip(&pivots) {
        let (rotation, translation) = joint
            .parent
            .and_then(|parent| posed.get(usize::from(parent)))
            .copied()
            .unwrap_or((Mat3::IDENTITY, Vec3::ZERO));
        posed.push(match *pivot {
            Some(pivot) => {
                let turned = rotation * turn;
                (turned, rotation * pivot + translation - turned * pivot)
            }
            None => (rotation, translation),
        });
    }
    mesh.vertices
        .iter()
        .enumerate()
        .map(|(index, vertex)| {
            let position = Vec3::from(vertex.position);
            // A vertex without weights, or bound to a palette entry or joint out of range (a mesh
            // the packer will refuse), stays put.
            let Some(influences) = skin.weights.get(index) else { return position };
            influences.binds.iter().zip(influences.weights).fold(Vec3::ZERO, |sum, (&bind, weight)| {
                let (rotation, translation) = skin
                    .binds
                    .get(usize::from(bind))
                    .and_then(|bind| posed.get(usize::from(bind.joint)))
                    .copied()
                    .unwrap_or((Mat3::IDENTITY, Vec3::ZERO));
                sum + weight * (rotation * position + translation)
            })
        })
        .collect()
}

/// Per vertex, each reason it must not move ([`LockCauses`]), each by position, so a split vertex's
/// copies count as one.
fn lock_causes(mesh: &ImportedMesh, group_of: &[usize], group_count: usize, pinned: &[bool]) -> LockCauses {
    // Per weld group: the first submesh that uses it, and whether a second one does.
    let mut owner: Vec<Option<usize>> = vec![None; group_count];
    let mut seam = vec![false; group_count];
    for (submesh, range) in mesh.lods[0].submeshes.iter().enumerate() {
        let indices =
            &mesh.indices[range.first_index as usize..(range.first_index + range.index_count) as usize];
        for &index in indices {
            let group = group_of[index as usize];
            match owner[group] {
                None => owner[group] = Some(submesh),
                Some(first) if first != submesh => seam[group] = true,
                Some(_) => {}
            }
        }
    }
    let mut pinned_groups = vec![false; group_count];
    for (&group, _) in group_of.iter().zip(pinned).filter(|(_, pinned)| **pinned) {
        pinned_groups[group] = true;
    }
    let mut moved = vec![false; group_count];
    for delta in mesh.morph_targets.iter().flat_map(|target| &target.deltas) {
        moved[group_of[delta.vertex as usize]] = true;
    }
    let mut morph = vec![false; group_count];
    if moved.contains(&true) {
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let groups = triangle.map(|index| group_of[index as usize]);
            if groups.iter().any(|&group| moved[group]) {
                groups.iter().for_each(|&group| morph[group] = true);
            }
        }
    }
    let per_vertex = |groups: &[bool]| group_of.iter().map(|&group| groups[group]).collect();
    LockCauses { seam: per_vertex(&seam), morph: per_vertex(&morph), pinned: per_vertex(&pinned_groups) }
}

/// Why the simplifier holds each vertex still, a flag a vertex for each cause: on a seam between two
/// submeshes (within the weld tolerance of a vertex another submesh uses), moved by a morph target or
/// sharing a triangle with one that is, or pinned by the caller. A sidecar's `lock_border` holds the open
/// border too, through meshoptimizer's own option, which [`open_border`] stands in for in the audit.
struct LockCauses {
    seam: Vec<bool>,
    morph: Vec<bool>,
    pinned: Vec<bool>,
}

impl LockCauses {
    /// Per vertex, whether any cause holds it: what the simplifier is given.
    fn any(&self) -> Vec<bool> {
        (0..self.seam.len())
            .map(|vertex| self.seam[vertex] || self.morph[vertex] || self.pinned[vertex])
            .collect()
    }
}

/// Per vertex, whether it lies on the mesh's open border: on an edge, between positions as welded within
/// the seam tolerance, that only one of LOD0's triangles has. meshoptimizer finds its border by exact position,
/// so where a mesh holds positions within the tolerance but apart, this counts fewer.
fn open_border(mesh: &ImportedMesh, group_of: &[usize], group_count: usize) -> Vec<bool> {
    let mut edges: Vec<(usize, usize)> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|triangle| {
            let groups = triangle.map(|index| group_of[index as usize]);
            [(groups[0], groups[1]), (groups[1], groups[2]), (groups[2], groups[0])]
        })
        .filter(|(a, b)| a != b)
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect();
    edges.sort_unstable();
    let mut on_border = vec![false; group_count];
    for run in edges.chunk_by(|a, b| a == b).filter(|run| run.len() == 1) {
        let (a, b) = run[0];
        on_border[a] = true;
        on_border[b] = true;
    }
    group_of.iter().map(|&group| on_border[group]).collect()
}

/// What the simplifier's locks cost a mesh (M6 K1's audit): how many of LOD0's vertices each cause holds
/// still, and every level of its chain built as the cook builds it and again with no vertex locked and
/// the border free, at the same triangle targets and error budgets. A dry run: nothing it makes is cooked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainAudit {
    /// The vertices LOD0's triangles use.
    pub vertices: u32,
    /// Of those, the ones on a seam between submeshes.
    pub seam: u32,
    /// The ones a morph target moves, or sharing a triangle with one it moves.
    pub morph: u32,
    /// The ones on the open border, where the sidecar's `lock_border` holds it (0 where it doesn't).
    pub border: u32,
    /// The ones a caller pinned.
    pub pinned: u32,
    /// The ones any of those hold.
    pub locked: u32,
    /// The chain the cook builds, before the mobile cook drops its first levels: each level it keeps.
    pub cooked: Vec<ChainLevel>,
    /// The same settings with nothing locked: each level that would be kept.
    pub relaxed: Vec<ChainLevel>,
}

/// One level of a chain in a [`ChainAudit`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainLevel {
    /// Which of the sidecar's levels: 1 for the first after LOD0.
    pub setting: u32,
    pub triangles: u32,
    pub vertices: u32,
    /// Its error, accumulated over the chain, in object-space meters, as the cooked level stores it.
    pub error: f32,
}

/// A dry run of the simplifier. On a base mesh it merges LOD0 by material as the cook does.
/// A mesh with baked levels or a canopy proxy is audited on a copy to keep their index ranges intact.
pub fn audit_chain(
    mesh: &mut ImportedMesh,
    settings: &LodSettings,
    seam_tolerance: f32,
    pinned: &[bool],
) -> ChainAudit {
    let mut copy = (mesh.lods.len() > 1 || mesh.proxy.is_some()).then(|| mesh.clone());
    let mesh = copy.as_mut().unwrap_or(mesh);
    let baked = take_baked(mesh);
    merge_by_material(mesh);
    let (groups, group_count) = bake::weld(&mesh.vertices, seam_tolerance);
    let causes = lock_causes(mesh, &groups, group_count, pinned);
    let border = if settings.lock_border {
        open_border(mesh, &groups, group_count)
    } else {
        vec![false; mesh.vertices.len()]
    };
    let mut used = vec![false; mesh.vertices.len()];
    for &index in &mesh.indices {
        used[index as usize] = true;
    }
    let count =
        |flags: &[bool]| flags.iter().zip(&used).filter(|&(&flag, &used)| flag && used).count() as u32;
    let locks = causes.any();
    let any: Vec<bool> = locks.iter().zip(&border).map(|(&lock, &border)| lock || border).collect();
    let positions: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.position).collect();
    let adapter = VertexDataAdapter::new(bytemuck::cast_slice(&positions), size_of::<[f32; 3]>(), 0)
        .expect("tightly packed positions");
    let scale = meshopt::simplify_scale(&adapter);
    let levels = |chain: Vec<Level>| -> Vec<ChainLevel> {
        chain
            .iter()
            .skip(1)
            .map(|level| ChainLevel {
                setting: level.setting as u32,
                triangles: (level.index_count() / 3) as u32,
                vertices: level.vertex_count() as u32,
                error: level.error * scale,
            })
            .collect()
    };
    let (cooked, relaxed) = if !baked.levels.is_empty() {
        // A foliage bake's levels: nothing locks them, so both are the bake's.
        let cooked = levels(baked_chain(mesh, &baked, scale));
        (cooked.clone(), cooked)
    } else if settings.levels.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let options = if settings.lock_border { SimplifyOptions::LockBorder } else { SimplifyOptions::None };
        let unlocked = vec![false; mesh.vertices.len()];
        (
            levels(lod_chain(mesh, settings, &locks, options, &adapter)),
            levels(lod_chain(mesh, settings, &unlocked, SimplifyOptions::None, &adapter)),
        )
    };
    ChainAudit {
        vertices: used.iter().filter(|&&used| used).count() as u32,
        seam: count(&causes.seam),
        morph: count(&causes.morph),
        border: count(&border),
        pinned: count(&causes.pinned),
        locked: count(&any),
        cooked,
        relaxed,
    }
}

/// Renumbers the vertices coarsest LOD first, drops the ones no level uses, and writes the
/// chain into `mesh`. `scale` turns relative errors into object-space meters.
fn reorder_vertices(mesh: &mut ImportedMesh, chain: &[Level], proxy: Option<&Part>, scale: f32) {
    // What `meshopt_optimizeVertexFetchRemap` computes, over the proxy and then the levels
    // coarsest first. (The `meshopt` crate's wrapper truncates the remap table when vertices go
    // unused, as they do when the mobile cook drops LOD0.)
    let mut remap = vec![u32::MAX; mesh.vertices.len()];
    let mut next = 0u32;
    for &index in proxy.iter().flat_map(|part| &part.indices) {
        let new = &mut remap[index as usize];
        if *new == u32::MAX {
            *new = next;
            next += 1;
        }
    }
    let mut prefixes = vec![0u32; chain.len()];
    for (level, prefix) in chain.iter().zip(&mut prefixes).rev() {
        for &index in level.parts.iter().flat_map(|part| &part.indices) {
            let new = &mut remap[index as usize];
            if *new == u32::MAX {
                *new = next;
                next += 1;
            }
        }
        *prefix = next;
    }

    reorder_by(&mut mesh.vertices, &remap, next as usize);
    reorder_by(&mut mesh.authored_outline, &remap, next as usize);
    if !mesh.foliage.is_empty() {
        reorder_by(&mut mesh.foliage, &remap, next as usize);
    }
    if let Some(skin) = mesh.skin.as_mut() {
        reorder_by(&mut skin.weights, &remap, next as usize);
    }
    for target in &mut mesh.morph_targets {
        target.deltas.retain_mut(|delta| {
            delta.vertex = remap[delta.vertex as usize];
            delta.vertex != u32::MAX
        });
        target.deltas.sort_by_key(|delta| delta.vertex);
    }

    mesh.indices.clear();
    mesh.lods = chain
        .iter()
        .zip(prefixes)
        .map(|(level, vertex_count)| {
            let submeshes = level
                .parts
                .iter()
                .map(|part| {
                    let first_index = mesh.indices.len() as u32;
                    mesh.indices.extend(part.indices.iter().map(|&index| remap[index as usize]));
                    Submesh { first_index, index_count: part.indices.len() as u32, material: part.material }
                })
                .collect();
            Lod { vertex_count, error: level.error * scale, submeshes }
        })
        .collect();
    mesh.proxy = proxy.map(|part| {
        let first_index = mesh.indices.len() as u32;
        mesh.indices.extend(part.indices.iter().map(|&index| remap[index as usize]));
        Submesh { first_index, index_count: part.indices.len() as u32, material: part.material }
    });
}

/// Moves `values[old]` to `remap[old]` for every vertex kept, into a vector of `len`.
fn reorder_by<T: Clone + Default>(values: &mut Vec<T>, remap: &[u32], len: usize) {
    let mut reordered = vec![T::default(); len];
    for (value, &new) in values.iter().zip(remap) {
        if new != u32::MAX {
            reordered[new as usize] = value.clone();
        }
    }
    *values = reordered;
}

#[cfg(test)]
mod tests;
