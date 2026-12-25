//! glTF 2.0 importer for `.gltf` and `.glb` files.
//!
//! Flattens the default scene into one [`ImportedMesh`]:
//!
//! - **Static primitives** take their node's world transform: positions by the matrix,
//!   normals by its inverse transpose. Mirrored transforms flip the triangle winding, as glTF
//!   requires (§3.7.4).
//! - **Skinned primitives** (a node with a mesh and a skin) stay in bind space, untransformed:
//!   glTF ignores a skinned mesh node's own transform (§3.7.3.3), and the skin's palette moves
//!   them. See "Skins" below.
//! - Each primitive (per node instance) becomes one submesh of LOD0.
//! - Each glTF material becomes a material slot, named after the material (`#<index>` for an
//!   unnamed one, `<name>#<index>` when two share a name, `#default` for glTF's default
//!   material), holding a generated [`AnimeCharacterMaterial`]: `baseColorFactor` is its base
//!   color, `alphaMode` and `alphaCutoff` its alpha, and material `extras` may set
//!   `shade_color` and `outline_color` (region 0's, linear RGB or RGBA, alpha ignored),
//!   `character_shading` (`[light-split threshold, softness, rim strength, outline width]`),
//!   `rim` (an object with any of the depth-offset rim's settings, M1 C5: `width`, `strength`,
//!   `threshold`, `fresnel`, `light_gate`, `back_light`) and `rim_regions` (`[[strength, width, overlap],
//!   …]`, one per region from region 0: the regions' rim scales, each region past the first a
//!   copy of region 0 but for them, which `_MATERIAL_ID` picks).
//!   Everything else keeps its default. In Blender these are custom properties on the
//!   material, exported with "Include → Custom Properties". A mesh's sidecar can bind slots to
//!   material documents instead (see [`sapphire_assets::material`]).
//! - `COLOR_0` RGB becomes the anime character vertex color, linear data as glTF defines it
//!   (`sapphire_assets::mesh`, "Vertex color and flags"): R ambient occlusion, G outline-width
//!   scale, B outline Z-offset scale. Its alpha is ignored. Without `COLOR_0` every channel
//!   is 1. Blender converts its byte color attributes from sRGB to linear on export, so data
//!   painted there belongs in a float color attribute.
//! - A `_MATERIAL_ID` attribute (SCALAR: float holding whole numbers, or unsigned byte or
//!   short, not normalized) gives each vertex a material ID from 0 to 7, the region its
//!   material shades it with when the material has no control map ([`VertexFlags`]). The
//!   renderer passes it on flat, from one vertex of each triangle, so a triangle's three
//!   vertices must share it ([`GltfImportError::MixedMaterialIds`]): vertices on a border
//!   between IDs are split, one per side. In Blender that is an integer attribute named
//!   `_MATERIAL_ID` on faces (or face corners), which the exporter writes to each corner,
//!   splitting vertices, with "Include → Attributes": the add-on paints and exports it
//!   (`tools/blender/sapphire`, M6 C3). Without one every vertex has ID 0.
//! - Missing normals are replaced by flat face normals.
//! - An `_OUTLINE_NORMAL` attribute (VEC3: float, or normalized byte or short) is an authored
//!   outline normal, in the same space as `NORMAL`. It wins over the welded bake
//!   ([`bake::outline_normals`](crate::bake::outline_normals)), which fills in every other
//!   vertex. Without either, a vertex's outline normal is its shading normal. Blender's exporter
//!   writes custom vectors as Blender stores them, in the object's Z-up space, where it moves a
//!   skinned mesh's normals into its armature's world and turns them Y-up, so the add-on's export
//!   gives `_OUTLINE_NORMAL` the same transform as it writes it.
//! - **The add-on's mark:** the add-on writes its version into the scene's extras
//!   ([`ADDON_MARK`], since 0.3.1). A file marked with a version known to export wrong
//!   ([`BAD_ADDON_VERSIONS`]) is refused; an unmarked one imports as it is, and `check` warns
//!   when it authors outline normals ([`addon_export`]).
//! - **GPU instancing** ([`INSTANCING`]) isn't supported: a file that requires it is refused, and one that
//!   only uses it draws each such node's mesh once, where the node stands, which `check` warns of
//!   ([`dropped_instances`]).
//!
//! # Skins
//!
//! When any node in the scene is skinned, the mesh gets one [`ImportedSkin`]:
//!
//! - **Skeleton:** every joint of every skin used, plus their ancestors, so model space is
//!   the scene's space and a non-joint parent (Blender's armature node) still transforms its
//!   joints. Joints are in depth-first order of the scene, children in glTF order, so parents
//!   come first; names are node names (`#<index>` for unnamed nodes) and the rest pose is
//!   each node's local transform.
//! - **Palette:** one entry per distinct (joint, inverse bind matrix) a skin uses, in first-use
//!   order. A missing `inverseBindMatrices` means identities.
//! - **Weights:** all `JOINTS_n`/`WEIGHTS_n` sets are read. Repeats of a joint are merged, and
//!   the four heaviest influences are kept and renormalized to sum to 1; any further ones are
//!   dropped (their weight goes to the kept four in proportion). A vertex with no positive
//!   weight is bound wholly to the skin's first joint.
//! - **Static parts of a skinned mesh** (weapons and accessories parented to a bone, props
//!   beside the character) are bound rigidly to their nearest ancestor joint, or to joint 0
//!   if they have none, through a palette entry that inverts that joint's rest transform. In
//!   the rest pose every palette entry is then the identity for them.
//!
//! # Morph targets
//!
//! Each target is named by the mesh's `extras.targetNames` (Blender writes them), or
//! `<mesh>/<index>` without one, and targets with one name merge across nodes and meshes:
//! a face, its eyelashes and its brows exported as separate objects then share one `blink`
//! weight. Two targets of one primitive with one name are an error. A target's default weight
//! is the node's `weights`, else the mesh's, else 0; a merged target takes the first one's.
//! Instances of one mesh whose nodes rest a target at different weights are the exception
//! (the review's AP-003): one target can't hold both, so the mesh's first instance merges as
//! above, and each other default gets a target of its own, named `<name>@<node>` (the node's
//! name, or `#<index>`; suffixed `#2`, `#3`… if taken), which that mesh's instances at that
//! default share. If any selected instance of a mesh has a weights channel in any animation,
//! all of that mesh's selected instances instead get their own targets, even at equal defaults:
//! a node's channel must not animate a sibling instance. Every instance then rests as its node
//! says, whatever the scene's order;
//! which one keeps the plain name follows the order. The scene import lists the targets each
//! mesh's target went to (`SceneImport::targets_of_morph`), so a VRM expression binding a
//! mesh's target drives it on every instance.
//! Position deltas take the static node's linear transform; normal deltas become the
//! difference of the transformed, normalized normals, exact at full weight. Vertices a target
//! moves by less than [`MORPH_POSITION_EPSILON`] and turns by less than
//! [`MORPH_NORMAL_EPSILON`] are left out. Tangent deltas are ignored: meshes carry no tangents.
//! Outline normals have no deltas of their own: the skinning pass turns each with its vertex's
//! morphed normal (M1 C4).
//!
//! glTF textures are ignored: they are separate sources (M1 A2) that material documents reference,
//! and VRM import (A6) extracts a file's embedded images as such sources. Animations are ignored
//! here too: a sidecar's `clips` setting cooks them, through [`clips`].
//! External buffers are part of the source: [`external_files`] lists them for the content
//! cache key.
//!
//! # Malformed files
//!
//! A bad file is an error saying what's wrong, and the cook's error names the file: never a panic,
//! a stack overflow or exhausted memory, so one bad model doesn't take a cook down with it. This
//! isn't a security boundary, only a promise to whoever adds a model.
//!
//! - **Accessors** are checked before a reader touches them, every one the importer reads: their
//!   types, counts, strides and byte ranges, sparse blocks included (`accessors`).
//! - **Nodes** form strict trees, as glTF requires (§3.5.3): a node reached twice is an error,
//!   since a small file could otherwise double its mesh at each level. The walk keeps its own
//!   stack, so a deep hierarchy can't overflow the thread's.
//! - **Counts** stay within [`SOURCE_BUDGET`], read from the accessors before their data is: a
//!   sparse accessor can claim any number of elements in a few hundred bytes.
//! - **Positions** are finite, in the mesh's space: a NaN would otherwise cook silently, to a
//!   corner of the mesh's bounds.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};

use ::gltf::accessor::DataType;
use ::gltf::buffer::Source;
use ::gltf::json::validation::{self, Checked, Validate as _};
use ::gltf::mesh::{Mode, Semantic};
use ::gltf::texture::WrappingMode;
use ::gltf::{Accessor, Document, Gltf, Material, Mesh, Node, Primitive, Scene};
use glam::{Mat3, Mat4, Vec3};
use sapphire_assets::character_maps::{MATERIAL_IDS, MaterialId};
use sapphire_assets::material::{AlphaMode, AnimeCharacterMaterial, CharacterRegion};
use sapphire_assets::mesh::{Lod, SkinBind, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags};
use sapphire_assets::skeleton::{Joint, JointTransform, MAX_JOINTS};
use sapphire_math::det;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};

use crate::cache::Stage;
use crate::color::unorm8;
use crate::import::{self, DEFAULT_SLOT, Levels, WrappedTexture, level_near_miss, level_suffix};
use crate::mesh::{
    ImportedDelta, ImportedMaterial, ImportedMesh, ImportedMorphTarget, ImportedSkin, SkinWeights,
};
use crate::sources::Sources;

pub use self::accessors::AccessorFault;

pub mod clips;

/// This importer, as cache keys know it. Bump the version whenever import output changes
/// for the same file. 16: retain finite influences alongside nonfinite weights.
/// 15: retain each authored level's vertex range.
/// 14: refuse ambiguous joint names across authored levels.
/// 13: measure authored levels on the surface at rest.
/// 12: a static part's rigid bind inverts its joint's rest transform through
/// `sapphire_math::det::mat4_inverse`, the same bits on every architecture (M4 C6). 11: isolate instances of
/// meshes with selected-node morph animation.
/// 10: validate cutoff/morph/sparse data and reserve authored morph names before splitting.
/// 9: instances of one mesh resting a morph target at different weights
/// get a target each (the review's AP-003). 8: generated materials take the material's
/// `doubleSided` (M1 C8). 7:
/// generated materials carry the depth-offset rim's settings and per-region rim scales from
/// material extras (M1 C5). 6: generated materials carry outlines v2's settings,
/// and VRM's MToon maps its outline widths onto the width's curve and its outline lighting mix
/// (M1 C4).
pub const IMPORTER: Stage = Stage { name: "gltf", version: 16 };

/// Morph deltas whose position moves less than this (meters, on every axis) and whose normal
/// changes less than [`MORPH_NORMAL_EPSILON`] are dropped as noise: a micrometer is far below
/// the position quantization of any mesh.
pub const MORPH_POSITION_EPSILON: f32 = 1e-6;
/// See [`MORPH_POSITION_EPSILON`]: 1e-4 is under a hundredth of a degree.
pub const MORPH_NORMAL_EPSILON: f32 = 1e-4;

/// The key of the glTF scene's extras that Sapphire's Blender add-on (`tools/blender/sapphire`, M6 C3) writes
/// its version under, on every export since 0.3.1: the add-on's mark.
pub const ADDON_MARK: &str = "sapphire_addon";

/// The add-on's versions whose exports the importer refuses, each with what is wrong with their files. 0.3.0
/// wrote a skinned mesh's `_OUTLINE_NORMAL` in its object's space where `NORMAL` is in its armature's world,
/// so on a rig away from the identity (an FBX's, turned 90° and scaled by 0.01) the outline grew along the
/// wrong directions. It wrote no mark, so its files arrive unmarked: `check`'s `unmarked-export` warns of
/// those, and this refuses a file marked with it.
///
/// **Adding a version bumps [`IMPORTER`]** (which moves every glTF mesh's key): a file's key is its bytes and
/// the importer's version, so without the bump a warm cache keeps serving the files it already cooked from a
/// version newly refused. `the_bad_addon_list_moves_the_importer` holds the two together.
pub const BAD_ADDON_VERSIONS: &[(&str, &str)] = &[(
    "0.3.0",
    "its outline normals on a rig that isn't at the identity are in another space than its normals",
)];

/// How much of a mesh one source may bring into a cook, checked from accessors' counts before
/// their data is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshBudget {
    /// Vertices, every primitive and node instance of the scene together.
    pub vertices: usize,
    /// Indices, likewise.
    pub indices: usize,
    /// Morph target deltas, likewise.
    pub morph_deltas: usize,
    /// In one primitive, vertices × `JOINTS_n` sets. Sets may share accessors, and each holds four
    /// influences per vertex in memory until the heaviest are picked.
    pub influence_sets: usize,
}

/// The budget of every glTF and VRM source. At the limit its vertices alone take 768 MiB, about
/// what an image at `image::SOURCE_BUDGET` does. The largest committed sources are hundreds of
/// times under it: a town piece's 37,888 vertices and the VRM character's 109,410 indices and
/// 44,537 morph deltas.
pub const SOURCE_BUDGET: MeshBudget =
    MeshBudget { vertices: 16 << 20, indices: 48 << 20, morph_deltas: 16 << 20, influence_sets: 64 << 20 };

/// Identifies a mesh primitive in error messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrimitiveRef {
    /// The mesh name, or `#<index>` when it has none.
    pub mesh: String,
    pub primitive: usize,
}

impl PrimitiveRef {
    fn new(mesh: &Mesh<'_>, primitive: &Primitive<'_>) -> Self {
        Self { mesh: describe(mesh.name(), Some(mesh.index())), primitive: primitive.index() }
    }
}

impl fmt::Display for PrimitiveRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mesh {} primitive {}", self.mesh, self.primitive)
    }
}

/// Errors from importing a glTF file.
#[derive(Debug, thiserror::Error)]
pub enum GltfImportError {
    #[error("failed to read {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("not a valid glTF 2.0 file")]
    Parse(#[source] ::gltf::Error),
    #[error("buffer {index} {problem}")]
    Buffer { index: usize, problem: String },
    #[error("the document has no scene to import")]
    NoScene,
    #[error("node {node} is reached twice; glTF node hierarchies must be strict trees")]
    NodeReachedTwice { node: usize },
    #[error("{at}: primitive mode {mode:?} is not supported; export triangles")]
    UnsupportedMode { at: PrimitiveRef, mode: Mode },
    #[error("{at}: has no POSITION attribute")]
    MissingPositions { at: PrimitiveRef },
    #[error("mesh {mesh}: malformed targetNames in mesh extras")]
    TargetNames {
        mesh: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("mesh {mesh}: its primitives disagree on the morph target count")]
    TargetCount { mesh: String },
    #[error("{at}: node {node}'s transform has no finite inverse for normals")]
    DegenerateTransform { at: PrimitiveRef, node: usize },
    #[error("{at}: vertex {vertex}'s NORMAL is not finite")]
    NonFiniteNormal { at: PrimitiveRef, vertex: usize },
    #[error("{at}: the {semantic} accessor has no readable data")]
    UnreadableAccessor { at: PrimitiveRef, semantic: String },
    #[error("{at}: {semantic} has {found} elements but POSITION has {expected}")]
    AttributeCount { at: PrimitiveRef, semantic: String, found: usize, expected: usize },
    #[error("{at}: the {semantic} accessor {fault}")]
    Accessor { at: PrimitiveRef, semantic: String, fault: AccessorFault },
    #[error("{at}: vertex {vertex}'s position {position:?} is not finite")]
    NonFinitePosition { at: PrimitiveRef, vertex: usize, position: [f32; 3] },
    #[error("{at}: {found} {what} is over the budget of {budget} for one source")]
    OverBudget { at: PrimitiveRef, what: &'static str, found: usize, budget: usize },
    #[error(
        "{at}: vertex {vertex} has _MATERIAL_ID {value}; material IDs are whole numbers below {MATERIAL_IDS}"
    )]
    MaterialIdOutOfRange { at: PrimitiveRef, vertex: usize, value: f32 },
    #[error(
        "{at}: triangle {triangle} has _MATERIAL_ID {ids:?} at its corners; a triangle's vertices must \
         share one ID (split vertices at region borders, as a face-corner attribute does)"
    )]
    MixedMaterialIds { at: PrimitiveRef, triangle: usize, ids: [u8; 3] },
    #[error("{at}: morph target {target} {semantic} at vertex {vertex} isn't finite")]
    NonFiniteMorph { at: PrimitiveRef, target: usize, semantic: &'static str, vertex: usize },
    #[error("{at}: index count {count} is not a multiple of 3")]
    NotTriangles { at: PrimitiveRef, count: usize },
    #[error("{at}: index {index} is out of range for {vertex_count} vertices")]
    IndexOutOfRange { at: PrimitiveRef, index: u32, vertex_count: usize },
    #[error("material {material}: alpha cutoff {cutoff} is outside Sapphire's supported range 0 to 1")]
    AlphaCutoff { material: String, cutoff: f32 },
    #[error("material {material}: invalid material extras")]
    MaterialExtras {
        material: String,
        #[source]
        source: serde_json::Error,
    },
    #[error("skin {skin}: joint node {node} is not in the imported scene")]
    JointNotInScene { skin: usize, node: usize },
    #[error("skin {skin} has no joints")]
    SkinWithoutJoints { skin: usize },
    #[error("skin {skin}: the inverseBindMatrices accessor {fault}")]
    InverseBindAccessor { skin: usize, fault: AccessorFault },
    #[error("skin {skin}: {found} inverse bind matrices for {expected} joints")]
    InverseBindMatrices { skin: usize, found: usize, expected: usize },
    #[error("the skeleton has more than {MAX_JOINTS} joints or 65536 palette entries")]
    TooManyJoints,
    #[error("{at}: vertex {vertex} names joint {joint}, but its skin has {joints}")]
    JointOutOfRange { at: PrimitiveRef, vertex: usize, joint: u16, joints: usize },
    #[error("{at}: two morph targets are both named {name:?}")]
    DuplicateMorphTarget { at: PrimitiveRef, name: String },
    #[error("joint node {node}'s rest transform has no inverse")]
    DegenerateJoint { node: usize },
    #[error("the scene's extras aren't JSON")]
    SceneExtras(#[source] serde_json::Error),
    #[error("the document isn't JSON")]
    Json(#[source] serde_json::Error),
    #[error(
        "the scene's extras hold {ADDON_MARK} {found}, where the Blender add-on writes its version as a string"
    )]
    AddonMark { found: String },
    #[error(
        "exported by the Blender add-on {version}, whose exports are refused: {why}; re-export it with the \
         current add-on"
    )]
    BadAddon { version: String, why: &'static str },
    #[error("the scene contains no triangles")]
    NoGeometry,
    #[error("the scene has more than u32::MAX vertices or indices")]
    TooLarge,
}

/// Imports a `.gltf` or `.glb` file. External buffers resolve relative to the file.
pub fn import(path: &Path) -> Result<ImportedMesh, GltfImportError> {
    let bytes =
        std::fs::read(path).map_err(|source| GltfImportError::Io { path: path.to_owned(), source })?;
    import_slice(&bytes, Beside::of(path, &Sources::default()))
}

/// Where the files a glTF names are, and what reads them.
#[derive(Clone, Copy, Debug)]
pub struct Beside<'a> {
    pub dir: &'a Path,
    pub files: &'a Sources,
}

impl<'a> Beside<'a> {
    /// What stands beside the file at `path`.
    pub fn of(path: &'a Path, files: &'a Sources) -> Option<Self> {
        path.parent().map(|dir| Self { dir, files })
    }
}

/// Imports glTF or GLB bytes. `beside` resolves relative buffer URIs; with `None`, only
/// self-contained files (GLB, or `data:` URIs) load.
pub fn import_slice(bytes: &[u8], beside: Option<Beside<'_>>) -> Result<ImportedMesh, GltfImportError> {
    let Gltf { document, blob } = parse(bytes).map_err(GltfImportError::Parse)?;
    let buffers = load_buffers(&document, beside, blob)?;
    import_scene(&document, &buffers, &[]).map(|scene| scene.mesh)
}

/// Whether the mesh of `bytes` is skinned, so its cook writes a skeleton too: any node of the scene
/// with a mesh and a skin or, for a source that cooks clips, any node its animations move
/// (`clips::animated_nodes`). The importer's skeleton exists exactly then.
pub fn has_skeleton(bytes: &[u8], clips: bool) -> Result<bool, GltfImportError> {
    let Gltf { document, .. } = parse(bytes).map_err(GltfImportError::Parse)?;
    if document.skins().len() == 0 && !clips {
        return Ok(false);
    }
    let scene =
        document.default_scene().or_else(|| document.scenes().next()).ok_or(GltfImportError::NoScene)?;
    let nodes = flatten(&document, &scene)?;
    let gltf_node =
        |visit: &SceneNode| document.nodes().nth(visit.node).expect("flattened from this document");
    let skinned = nodes.iter().map(gltf_node).any(|node| node.mesh().is_some() && node.skin().is_some());
    let moved = || {
        let animated = clips::animated_nodes(&document);
        nodes.iter().any(|visit| animated.binary_search(&visit.node).is_ok())
    };
    Ok(skinned || (clips && moved()))
}

/// What a glTF file says of the Blender add-on that exported it, for `check`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddonExport {
    /// The add-on's version its scene's extras carry ([`ADDON_MARK`]), or `None` for a file it didn't mark:
    /// Blender's exporter alone, another tool, or the add-on before 0.3.1.
    pub version: Option<String>,
    /// Whether any of its primitives authors outline normals (`_OUTLINE_NORMAL`).
    pub outline_normals: bool,
}

/// [`AddonExport`] of a glTF's JSON document ([`read_json`]), read as JSON alone: the default scene's mark
/// (the first scene's, as on import) and every primitive's attributes. A mark that isn't a string is an
/// error, as on import.
pub fn addon_export(json: &[u8]) -> Result<AddonExport, GltfImportError> {
    let root: serde_json::Value = serde_json::from_slice(json).map_err(GltfImportError::Json)?;
    let scene = root.get("scene").and_then(serde_json::Value::as_u64).unwrap_or(0);
    let extras = usize::try_from(scene).ok().and_then(|scene| root.get("scenes")?.get(scene)?.get("extras"));
    let outline = format!("_{OUTLINE_NORMAL}");
    let outline_normals = root
        .get("meshes")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|mesh| mesh.get("primitives")?.as_array())
        .flatten()
        .any(|primitive| {
            primitive.get("attributes").and_then(|attributes| attributes.get(&outline)).is_some()
        });
    Ok(AddonExport { version: mark(extras)?, outline_normals })
}

/// The extension that draws a node's mesh at many instances' transforms.
pub const INSTANCING: &str = "EXT_mesh_gpu_instancing";

/// What the import loses of a glTF's instances ([`INSTANCING`]), from its JSON document alone ([`read_json`]):
/// each instanced node of its scene draws its mesh once. `None` for a file without any.
pub fn dropped_instances(json: &[u8]) -> Result<Option<String>, GltfImportError> {
    let Gltf { document, .. } = parse(json).map_err(GltfImportError::Parse)?;
    let scene =
        document.default_scene().or_else(|| document.scenes().next()).ok_or(GltfImportError::NoScene)?;
    // Each node's name and instances: every attribute has one element an instance.
    let mut instanced: Vec<(String, usize)> = Vec::new();
    for visit in flatten(&document, &scene)? {
        let node = document.nodes().nth(visit.node).expect("flattened from this document");
        let Some(instancing) = node.extension_value(INSTANCING).filter(|_| node.mesh().is_some()) else {
            continue;
        };
        let attributes = instancing.get("attributes").and_then(serde_json::Value::as_object);
        let count = attributes
            .into_iter()
            .flat_map(|attributes| attributes.values())
            .filter_map(|accessor| usize::try_from(accessor.as_u64()?).ok())
            .filter_map(|accessor| document.accessors().nth(accessor))
            .map(|accessor| accessor.count())
            .max()
            .unwrap_or(0);
        instanced.push((node.name().map_or_else(|| format!("#{}", node.index()), str::to_owned), count));
    }
    let Some((name, count)) = instanced.first() else { return Ok(None) };
    let total = instanced.iter().fold(0_usize, |total, (_, count)| total.saturating_add(*count));
    let more = match instanced.len() - 1 {
        0 => String::new(),
        more => format!(" (and {more} more like it)"),
    };
    Ok(Some(format!(
        "`{INSTANCING}` isn't read, so its {total} instances are dropped: node `{name}` has {count}{more}, and its \
         mesh is drawn once, where the node stands. Export the instances as nodes or as one mesh"
    )))
}

/// How a texture's sampler wraps it, with the texture's name, its image's, or its index.
pub(super) fn wrapped(texture: &::gltf::Texture<'_>) -> WrappedTexture {
    let name = texture.name().or(texture.source().name());
    let sampler = texture.sampler();
    (
        name.map_or_else(|| format!("#{}", texture.index()), str::to_owned),
        [sampler.wrap_s(), sampler.wrap_t()],
    )
}

/// Whether any of the document's textures is clamped or mirrored, so there may be a wrap to lose.
pub(super) fn has_edges(document: &Document) -> bool {
    document.textures().any(|texture| wrapped(&texture).1 != [WrappingMode::Repeat; 2])
}

/// What `check`'s `texture-wrap` says of a glTF, a message a material: its textures over `TEXCOORD_0`, the set the
/// import reads, that are clamped or mirrored where the UVs leave 0 to 1. The mesh is read only if a texture is.
pub fn lost_wraps(bytes: &[u8], beside: Option<Beside<'_>>) -> Result<Vec<String>, GltfImportError> {
    let Gltf { document, blob } = parse(bytes).map_err(GltfImportError::Parse)?;
    if !has_edges(&document) {
        return Ok(Vec::new());
    }
    let buffers = load_buffers(&document, beside, blob)?;
    let SceneImport { mesh, slot_of_material, .. } = import_scene(&document, &buffers, &[])?;
    let mut lost = Vec::new();
    for material in document.materials() {
        let Some(&slot) = slot_of_material.get(&material.index()) else { continue };
        let pbr = material.pbr_metallic_roughness();
        let infos = [pbr.base_color_texture(), pbr.metallic_roughness_texture(), material.emissive_texture()];
        let mut textures: Vec<(::gltf::Texture<'_>, u32)> =
            infos.into_iter().flatten().map(|info| (info.texture(), info.tex_coord())).collect();
        textures.extend(material.normal_texture().map(|normal| (normal.texture(), normal.tex_coord())));
        textures.extend(material.occlusion_texture().map(|ao| (ao.texture(), ao.tex_coord())));
        let read: Vec<WrappedTexture> =
            textures.iter().filter(|(_, set)| *set == 0).map(|(texture, _)| wrapped(texture)).collect();
        lost.extend(import::lost_wrap(&mesh, slot, &read));
    }
    Ok(lost)
}

/// The JSON document of the glTF or GLB at `path`, read alone: a GLB's JSON chunk, without its binary one.
pub fn read_json(path: &Path) -> Result<Vec<u8>, GltfImportError> {
    use std::io::Read as _;

    let io = |source| GltfImportError::Io { path: path.to_owned(), source };
    let mut file = std::fs::File::open(path).map_err(io)?;
    let mut header = [0; 20];
    let mut read = 0;
    while read < header.len() {
        match file.read(&mut header[read..]).map_err(io)? {
            0 => break,
            n => read += n,
        }
    }
    if read < header.len() || &header[..4] != b"glTF" || &header[16..20] != b"JSON" {
        let mut json = header[..read].to_vec();
        file.read_to_end(&mut json).map_err(io)?;
        return Ok(json);
    }
    let length = u32::from_le_bytes([header[12], header[13], header[14], header[15]]);
    let mut json = Vec::new();
    file.take(u64::from(length)).read_to_end(&mut json).map_err(io)?;
    Ok(json)
}

/// The add-on's version `scene`'s extras carry, if it marked the file.
fn addon_version(scene: &Scene<'_>) -> Result<Option<String>, GltfImportError> {
    let Some(raw) = scene.extras() else {
        return Ok(None);
    };
    let value: serde_json::Value = serde_json::from_str(raw.get()).map_err(GltfImportError::SceneExtras)?;
    mark(Some(&value))
}

/// The add-on's version a scene's `extras` carry, if any. Extras that aren't an object carry no mark (glTF
/// recommends an object but doesn't require one).
fn mark(extras: Option<&serde_json::Value>) -> Result<Option<String>, GltfImportError> {
    match extras.and_then(|extras| extras.get(ADDON_MARK)) {
        None => Ok(None),
        Some(serde_json::Value::String(version)) => Ok(Some(version.clone())),
        Some(found) => Err(GltfImportError::AddonMark { found: found.to_string() }),
    }
}

/// A GLB's header: its magic, version and length, four bytes each.
const GLB_HEADER_LEN: usize = 12;

/// Parses and validates a document as [`Gltf::from_slice`] does: every importer's way in. The
/// crate's validation panics on a primitive whose `POSITION` names no accessor (it indexes the
/// accessors with it, unchecked, to read its bounds), so that is checked first. It never visits an
/// animation channel's target, whose node and property the crate's readers then unwrap, so those
/// are checked here too. It also takes a GLB's header off the length the header gives, unchecked. And it
/// refuses an accessor with neither a buffer view nor sparse values, which glTF 2.0 defines as zeros
/// (Blender can write a shape key that moves nothing so), so that one fault is let through: the crate's
/// readers give nothing for such an accessor, and what reads it fills in zeros.
pub(crate) fn parse(bytes: &[u8]) -> Result<Gltf, ::gltf::Error> {
    if let Some((header, _)) = bytes.split_first_chunk::<GLB_HEADER_LEN>()
        && header.starts_with(b"glTF")
    {
        let length = u32::from_le_bytes([header[8], header[9], header[10], header[11]]);
        if (length as usize) < GLB_HEADER_LEN {
            let length_read = bytes.len();
            return Err(::gltf::Error::Binary(::gltf::binary::Error::Length { length, length_read }));
        }
    }
    let Gltf { document, blob } = Gltf::from_slice_without_validation(bytes)?;
    let json = document.into_json();
    let mut faults = Vec::new();
    for (m, mesh) in json.meshes.iter().enumerate() {
        for (p, primitive) in mesh.primitives.iter().enumerate() {
            let position = primitive.attributes.get(&Checked::Valid(Semantic::Positions));
            if position.is_some_and(|accessor| accessor.value() >= json.accessors.len()) {
                let primitive =
                    ::gltf::json::Path::new().field("meshes").index(m).field("primitives").index(p);
                faults.push((
                    primitive.field("attributes").key("POSITION"),
                    validation::Error::IndexOutOfBounds,
                ));
            }
        }
    }
    for (a, animation) in json.animations.iter().enumerate() {
        for (c, channel) in animation.channels.iter().enumerate() {
            let target = || {
                let channel = ::gltf::json::Path::new().field("animations").index(a).field("channels");
                channel.index(c).field("target")
            };
            if channel.target.node.value() >= json.nodes.len() {
                faults.push((target().field("node"), validation::Error::IndexOutOfBounds));
            }
            if !matches!(channel.target.path, Checked::Valid(_)) {
                faults.push((target().field("path"), validation::Error::Invalid));
            }
        }
    }
    if faults.is_empty() {
        json.validate(&json, ::gltf::json::Path::new, &mut |path, error| {
            let path = path();
            if error != validation::Error::Missing || !is_accessor_view(path.as_str()) {
                faults.push((path, error));
            }
        });
    }
    if !faults.is_empty() {
        return Err(::gltf::Error::Validation(faults));
    }
    Ok(Gltf { document: Document::from_json_without_validation(json), blob })
}

/// Whether `path` is an accessor's own `bufferView`: `accessors[3].bufferView`.
fn is_accessor_view(path: &str) -> bool {
    path.strip_prefix("accessors[")
        .and_then(|rest| rest.strip_suffix("].bufferView"))
        .is_some_and(|index| index.bytes().all(|byte| byte.is_ascii_digit()))
}

/// A scene as imported, with where the importer put the document's nodes and materials: what
/// importers that build on this one (VRM, M1 A6) need to address the mesh by glTF index.
#[derive(Clone, Debug)]
pub(crate) struct SceneImport {
    pub mesh: ImportedMesh,
    /// The skeleton joint of each node that is one.
    pub joint_of_node: HashMap<usize, u16>,
    /// The material slot of each glTF material a primitive uses (`None`: glTF's default).
    pub slot_of_material: HashMap<Option<usize>, u32>,
    /// Per glTF mesh and morph target index, the merged targets its instances took, in
    /// increasing order: one, unless instances rest at different weights.
    pub targets_of_morph: HashMap<(usize, usize), Vec<u32>>,
    /// Per selected-scene node and morph target, the target that instance drives.
    pub targets_of_node: HashMap<(usize, usize), u32>,
}

/// Imports the default scene of a parsed document whose buffers are loaded. Nodes in
/// `extra_joints` join the skeleton, with their ancestors, as if a skin used them: a VRM's
/// spring bones, colliders and constraint targets may be nodes no vertex is weighted to. Nodes
/// that aren't in the scene are left out, for the caller to report.
pub(crate) fn import_scene(
    document: &Document,
    buffers: &[Vec<u8>],
    extra_joints: &[usize],
) -> Result<SceneImport, GltfImportError> {
    import_scene_within(document, buffers, extra_joints, SOURCE_BUDGET, Levels::All, Default::default())
}

/// One authored level of glTF or GLB bytes (M6 C14, [`crate::authored_levels`]): the mesh of the scene's nodes
/// at `level` alone, a node's level being its name's `_LOD<n>` ([`level_suffix`]) or its parent's, else 0. Its
/// skeleton is the one those nodes' skins make.
pub fn import_level(
    bytes: &[u8],
    beside: Option<Beside<'_>>,
    level: u32,
) -> Result<ImportedMesh, GltfImportError> {
    let Gltf { document, blob } = parse(bytes).map_err(GltfImportError::Parse)?;
    let buffers = load_buffers(&document, beside, blob)?;
    import_scene_within(&document, &buffers, &[], SOURCE_BUDGET, Levels::Only(level), Default::default())
        .map(|scene| scene.mesh)
}

/// The authored levels of the default scene's nodes with a mesh (M6 C14), as [`import_level`] reads them,
/// increasing: `[0]` for a scene with no node named `_LOD<n>`. Reads the JSON alone.
pub fn mesh_levels(bytes: &[u8]) -> Result<Vec<u32>, GltfImportError> {
    let Gltf { document, .. } = parse(bytes).map_err(GltfImportError::Parse)?;
    let scene =
        document.default_scene().or_else(|| document.scenes().next()).ok_or(GltfImportError::NoScene)?;
    let nodes = flatten(&document, &scene)?;
    let levels = node_levels(&document, &nodes);
    let mut found: Vec<u32> = (nodes.iter().zip(&levels))
        .filter(|(visit, _)| document.nodes().nth(visit.node).is_some_and(|node| node.mesh().is_some()))
        .map(|(_, &level)| level)
        .collect();
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

/// Each visit's authored level (M6 C14): its name's `_LOD<n>`, else its parent's, else 0.
fn node_levels(document: &Document, nodes: &[SceneNode]) -> Vec<u32> {
    let mut levels: Vec<u32> = Vec::with_capacity(nodes.len());
    for visit in nodes {
        let node = document.nodes().nth(visit.node).expect("flattened from this document");
        let named = node.name().and_then(level_suffix);
        levels.push(named.or_else(|| visit.parent.map(|parent| levels[parent])).unwrap_or(0));
    }
    levels
}

/// The scene's node names that look like a level's but aren't ([`level_near_miss`]), in scene order.
pub fn level_near_misses(bytes: &[u8]) -> Result<Vec<String>, GltfImportError> {
    let Gltf { document, .. } = parse(bytes).map_err(GltfImportError::Parse)?;
    let scene =
        document.default_scene().or_else(|| document.scenes().next()).ok_or(GltfImportError::NoScene)?;
    let nodes = flatten(&document, &scene)?;
    Ok((nodes.iter())
        .filter_map(|visit| document.nodes().nth(visit.node).and_then(|node| node.name().map(str::to_owned)))
        .filter(|name| level_near_miss(name))
        .collect())
}

/// Whether each visit's mesh is read under `select`: every one, or those at its level ([`node_levels`]).
fn selected_meshes(document: &Document, nodes: &[SceneNode], select: Levels) -> Vec<bool> {
    match select {
        Levels::All => vec![true; nodes.len()],
        Levels::Only(level) => node_levels(document, nodes).into_iter().map(|at| at == level).collect(),
    }
}

/// [`import_scene`], within `budget`, reading the meshes `select` picks.
pub(super) fn import_scene_within(
    document: &Document,
    buffers: &[Vec<u8>],
    extra_joints: &[usize],
    budget: MeshBudget,
    select: Levels,
    mut animated_morph_meshes: std::collections::HashSet<usize>,
) -> Result<SceneImport, GltfImportError> {
    // Blender always writes `scene`; fall back to the first scene for files that don't.
    let scene =
        document.default_scene().or_else(|| document.scenes().next()).ok_or(GltfImportError::NoScene)?;
    if let Some(version) = addon_version(&scene)?
        && let Some(&(_, why)) = BAD_ADDON_VERSIONS.iter().find(|(bad, _)| *bad == version)
    {
        return Err(GltfImportError::BadAddon { version, why });
    }
    // No axis conversion, deliberately: glTF 2.0 (§3.4) is +Y up, meters, with assets
    // facing +Z, and so is engine object space (as is VRM 1.0). Blender's exporter already
    // converts from its +Z-up space, so source coordinates pass through unchanged.
    let nodes = flatten(document, &scene)?;
    let meshes = selected_meshes(document, &nodes, select);
    let skeleton = Skeleton::build(document, &nodes, &meshes, buffers, extra_joints)?;
    let mut selected_nodes = vec![false; document.nodes().len()];
    for (visit, &selected) in nodes.iter().zip(&meshes) {
        selected_nodes[visit.node] = selected;
    }
    for animation in document.animations() {
        for channel in animation.channels() {
            let target = channel.target();
            let node = target.node();
            if matches!(target.property(), ::gltf::animation::Property::MorphTargetWeights)
                && selected_nodes[node.index()]
                && let Some(mesh) = node.mesh()
            {
                animated_morph_meshes.insert(mesh.index());
            }
        }
    }
    let mut reserved_targets = std::collections::HashSet::new();
    for mesh in document.nodes().filter(|node| selected_nodes[node.index()]).filter_map(|node| node.mesh()) {
        let count = morph_target_count(&mesh)?;
        let names = morph_target_names(&mesh)?;
        reserved_targets.extend((0..count).map(|k| morph_target_name(&mesh, &names, k)));
    }
    let mut builder = Builder {
        buffers,
        mesh: ImportedMesh { lods: vec![Lod::default()], ..ImportedMesh::default() },
        materials: HashMap::new(),
        slot_names: slot_names(document),
        skeleton,
        targets: HashMap::new(),
        reserved_targets,
        instances: HashMap::new(),
        animated_morph_meshes,
        targets_of_node: HashMap::new(),
        budget,
        morph_deltas: 0,
    };
    for (instance, scene_node) in nodes.iter().enumerate().filter(|&(instance, _)| meshes[instance]) {
        let node = document.nodes().nth(scene_node.node).expect("flattened from this document");
        if let Some(mesh) = node.mesh() {
            for primitive in mesh.primitives() {
                builder.add_primitive(&nodes, instance, &node, &mesh, &primitive)?;
            }
        }
    }
    let joint_of_node =
        builder.skeleton.as_ref().map(|skeleton| skeleton.joint_of.clone()).unwrap_or_default();
    let slot_of_material = builder.materials.clone();
    let targets_of_morph = builder
        .instances
        .iter()
        .map(|(&morph, instances)| {
            let mut targets: Vec<u32> = instances.iter().map(|instance| instance.target as u32).collect();
            targets.sort_unstable();
            targets.dedup();
            (morph, targets)
        })
        .collect();
    let targets_of_node = std::mem::take(&mut builder.targets_of_node);
    Ok(SceneImport {
        mesh: builder.finish()?,
        joint_of_node,
        slot_of_material,
        targets_of_morph,
        targets_of_node,
    })
}

/// A scene's joints, parents first, and the joint of each node that is one.
pub(crate) type SceneJoints = (Vec<Joint>, HashMap<usize, u16>);

/// The skeleton [`import_scene`] would make, without its mesh, so a file's geometry can be left
/// unread (or be absent): the joints, parents first, and the joint of each node that is one.
/// `None` if nothing is skinned and `extra_joints` holds no node of the scene.
pub(crate) fn scene_joints(
    document: &Document,
    extra_joints: &[usize],
) -> Result<Option<SceneJoints>, GltfImportError> {
    let scene =
        document.default_scene().or_else(|| document.scenes().next()).ok_or(GltfImportError::NoScene)?;
    let nodes = flatten(document, &scene)?;
    let skeleton = Skeleton::joints(document, &nodes, &vec![true; nodes.len()], extra_joints)?;
    Ok(skeleton.map(|(skeleton, _)| (skeleton.joints, skeleton.joint_of)))
}

/// One visit of a node in the scene's depth-first walk: its only one, since the nodes are trees.
struct SceneNode {
    node: usize,
    /// The visit of the parent node.
    parent: Option<usize>,
    world: Mat4,
}

/// The scene's nodes in depth-first order, children in glTF order, with world transforms. The
/// walk keeps its own stack, on which a node goes at most once: a hierarchy may be as deep as its
/// file is long.
fn flatten(document: &Document, scene: &Scene<'_>) -> Result<Vec<SceneNode>, GltfImportError> {
    let mut reached = vec![false; document.nodes().len()];
    let mut reach = |node: &Node<'_>| {
        if std::mem::replace(&mut reached[node.index()], true) {
            return Err(GltfImportError::NodeReachedTwice { node: node.index() });
        }
        Ok(())
    };
    let mut out: Vec<SceneNode> = Vec::new();
    // Each node's children go on in reverse, so its first child comes off next.
    let mut stack: Vec<(Node<'_>, Option<usize>)> = Vec::new();
    for node in scene.nodes() {
        reach(&node)?;
        stack.push((node, None));
    }
    stack.reverse();
    while let Some((node, parent)) = stack.pop() {
        let parent_world = parent.map_or(Mat4::IDENTITY, |parent| out[parent].world);
        let world = parent_world * Mat4::from_cols_array_2d(&node.transform().matrix());
        let visit_index = out.len();
        out.push(SceneNode { node: node.index(), parent, world });
        let first_child = stack.len();
        for child in node.children() {
            reach(&child)?;
            stack.push((child, Some(visit_index)));
        }
        stack[first_child..].reverse();
    }
    Ok(out)
}

/// The mesh's skeleton and palette while primitives are added.
struct Skeleton {
    joints: Vec<Joint>,
    /// Model-space rest transform per joint.
    rest_world: Vec<Mat4>,
    /// Skeleton joint of each node that is one.
    joint_of: HashMap<usize, u16>,
    binds: Vec<SkinBind>,
    /// Palette entry of each (joint, inverse bind matrix bits).
    bind_of: HashMap<(u16, [u32; 16]), u16>,
    /// Per glTF skin used: the palette entry of each of its joints, in skin order.
    skin_binds: HashMap<usize, Vec<u16>>,
    /// Per vertex added so far.
    weights: Vec<SkinWeights>,
}

impl Skeleton {
    /// The skeleton of every skin a scene node whose mesh is read (`meshes`, by visit) uses and of
    /// `extra_joints` (those in the scene), or `None` if no such node is skinned and there are no extra joints.
    fn build(
        document: &Document,
        nodes: &[SceneNode],
        meshes: &[bool],
        buffers: &[Vec<u8>],
        extra_joints: &[usize],
    ) -> Result<Option<Self>, GltfImportError> {
        let Some((mut skeleton, skins)) = Self::joints(document, nodes, meshes, extra_joints)? else {
            return Ok(None);
        };
        for skin in &skins {
            let joints: Vec<usize> = skin.joints().map(|joint| joint.index()).collect();
            let matrices = inverse_bind_matrices(skin, joints.len(), buffers)?;
            let binds = joints
                .iter()
                .zip(matrices)
                .map(|(node, matrix)| skeleton.bind(skeleton.joint_of[node], matrix))
                .collect::<Result<_, _>>()?;
            skeleton.skin_binds.insert(skin.index(), binds);
        }
        Ok(Some(skeleton))
    }

    /// [`Self::build`]'s joints, reading no buffer, with the skins that use them. A source wanted
    /// for its animations stops here.
    fn joints<'a>(
        document: &'a Document,
        nodes: &[SceneNode],
        meshes: &[bool],
        extra_joints: &[usize],
    ) -> Result<Option<(Self, Vec<::gltf::Skin<'a>>)>, GltfImportError> {
        let gltf_node = |index: usize| document.nodes().nth(index).expect("flattened from this document");
        let mut skins: Vec<::gltf::Skin<'_>> = Vec::new();
        for scene_node in
            nodes.iter().zip(meshes).filter(|(_, read)| **read).map(|(scene_node, _)| scene_node)
        {
            let node = gltf_node(scene_node.node);
            if let (Some(_), Some(skin)) = (node.mesh(), node.skin())
                && !skins.iter().any(|known| known.index() == skin.index())
            {
                skins.push(skin);
            }
        }
        let visit_of: HashMap<usize, usize> =
            nodes.iter().enumerate().map(|(visit, scene_node)| (scene_node.node, visit)).collect();
        let extra_visits: Vec<usize> =
            extra_joints.iter().filter_map(|node| visit_of.get(node).copied()).collect();
        if skins.is_empty() && extra_visits.is_empty() {
            return Ok(None);
        }
        // Every joint and its ancestors, stopping at the first already in: otherwise many joints
        // deep in a hierarchy would each walk it.
        let mut included = vec![false; nodes.len()];
        let mut include = |mut visit: Option<usize>| {
            while let Some(current) = visit.filter(|&current| !included[current]) {
                included[current] = true;
                visit = nodes[current].parent;
            }
        };
        for skin in &skins {
            if skin.joints().next().is_none() {
                return Err(GltfImportError::SkinWithoutJoints { skin: skin.index() });
            }
            for joint in skin.joints() {
                include(Some(
                    *visit_of.get(&joint.index()).ok_or(GltfImportError::JointNotInScene {
                        skin: skin.index(),
                        node: joint.index(),
                    })?,
                ));
            }
        }
        for &visit in &extra_visits {
            include(Some(visit));
        }
        let mut skeleton = Self {
            joints: Vec::new(),
            rest_world: Vec::new(),
            joint_of: HashMap::new(),
            binds: Vec::new(),
            bind_of: HashMap::new(),
            skin_binds: HashMap::new(),
            weights: Vec::new(),
        };
        for (visit, scene_node) in nodes.iter().enumerate() {
            if !included[visit] {
                continue;
            }
            let index = super::joint_index(skeleton.joints.len()).ok_or(GltfImportError::TooManyJoints)?;
            let node = gltf_node(scene_node.node);
            let parent = scene_node.parent.map(|parent| skeleton.joint_of[&nodes[parent].node]);
            let (translation, rotation, scale) = node.transform().decomposed();
            skeleton.joints.push(Joint {
                name: node.name().map_or_else(|| format!("#{}", node.index()), str::to_owned),
                parent,
                rest: JointTransform { translation, rotation, scale },
            });
            skeleton.rest_world.push(scene_node.world);
            skeleton.joint_of.insert(scene_node.node, index);
        }
        Ok(Some((skeleton, skins)))
    }

    /// The palette entry for `joint` with `inverse_bind_matrix`, added if new.
    fn bind(&mut self, joint: u16, inverse_bind_matrix: [[f32; 4]; 4]) -> Result<u16, GltfImportError> {
        let bits: [u32; 16] = bytemuck::cast(inverse_bind_matrix.map(|column| column.map(f32::to_bits)));
        if let Some(&bind) = self.bind_of.get(&(joint, bits)) {
            return Ok(bind);
        }
        let bind = u16::try_from(self.binds.len()).map_err(|_| GltfImportError::TooManyJoints)?;
        self.binds.push(SkinBind { joint, inverse_bind_matrix });
        self.bind_of.insert((joint, bits), bind);
        Ok(bind)
    }

    /// The palette entry that binds a static part at scene visit `visit` rigidly: to its
    /// nearest ancestor joint (or itself), else joint 0.
    fn rigid_bind(&mut self, nodes: &[SceneNode], visit: usize) -> Result<u16, GltfImportError> {
        let mut current = Some(visit);
        let joint = loop {
            match current {
                Some(at) => match self.joint_of.get(&nodes[at].node) {
                    Some(&joint) => break joint,
                    None => current = nodes[at].parent,
                },
                None => break 0,
            }
        };
        let inverse = det::mat4_inverse(&self.rest_world[usize::from(joint)]);
        if !inverse.is_finite() {
            let node = self.joint_of.iter().find(|&(_, &j)| j == joint).map_or(0, |(&node, _)| node);
            return Err(GltfImportError::DegenerateJoint { node });
        }
        self.bind(joint, inverse.to_cols_array_2d())
    }
}

/// The inverse bind matrix of each of `skin`'s `joints`: identities if it names none.
fn inverse_bind_matrices(
    skin: &::gltf::Skin<'_>,
    joints: usize,
    buffers: &[Vec<u8>],
) -> Result<Vec<[[f32; 4]; 4]>, GltfImportError> {
    let Some(accessor) = skin.inverse_bind_matrices() else {
        return Ok(vec![Mat4::IDENTITY.to_cols_array_2d(); joints]);
    };
    accessors::check(&accessor, &accessors::INVERSE_BIND_MATRICES, buffers)
        .map_err(|fault| GltfImportError::InverseBindAccessor { skin: skin.index(), fault })?;
    if accessor.count() != joints {
        return Err(GltfImportError::InverseBindMatrices {
            skin: skin.index(),
            found: accessor.count(),
            expected: joints,
        });
    }
    let reader = skin.reader(|buffer| buffers.get(buffer.index()).map(Vec::as_slice));
    // A checked accessor the reader gives nothing for has no data: zeros.
    Ok(reader.read_inverse_bind_matrices().map_or_else(|| vec![[[0.0; 4]; 4]; joints], Iterator::collect))
}

/// Loads every buffer of `document`: the GLB binary chunk, base64 `data:` URIs, or files
/// `beside` it. This is `gltf::import_buffers`, whose `import` feature would also
/// build an image decoder (`image`) the pipeline doesn't use until textures arrive in M1.
pub(crate) fn load_buffers(
    document: &Document,
    beside: Option<Beside<'_>>,
    mut blob: Option<Vec<u8>>,
) -> Result<Vec<Vec<u8>>, GltfImportError> {
    let problem = |index, problem: String| GltfImportError::Buffer { index, problem };
    document
        .buffers()
        .map(|buffer| {
            let index = buffer.index();
            let mut data = match buffer.source() {
                Source::Bin => {
                    blob.take().ok_or_else(|| problem(index, "needs the GLB binary chunk".into()))?
                }
                Source::Uri(uri) => match uri.strip_prefix("data:") {
                    Some(data_uri) => decode_data_uri(data_uri)
                        .ok_or_else(|| problem(index, "has a malformed base64 data URI".into()))?,
                    None => {
                        let beside = beside.ok_or_else(|| {
                            problem(
                                index,
                                format!("is the external file {uri:?}, but there is no base directory"),
                            )
                        })?;
                        let path = beside.dir.join(external_file(index, uri)?);
                        beside.files.bytes(&path).map_err(|source| GltfImportError::Io { path, source })?
                    }
                },
            };
            if data.len() < buffer.length() {
                return Err(problem(
                    index,
                    format!("holds {} bytes but declares {}", data.len(), buffer.length()),
                ));
            }
            // Pad to whole words, as `gltf::import_buffers` does: accessors may read the last one.
            data.resize(data.len().next_multiple_of(4), 0);
            Ok(data)
        })
        .collect()
}

/// The files a glTF or GLB document reads besides itself (its external buffers), as paths
/// relative to its directory, sorted and without duplicates.
pub fn external_files(bytes: &[u8]) -> Result<Vec<String>, GltfImportError> {
    let Gltf { document, .. } = parse(bytes).map_err(GltfImportError::Parse)?;
    let mut files = document
        .buffers()
        .filter_map(|buffer| match buffer.source() {
            Source::Uri(uri) if !uri.starts_with("data:") => Some(external_file(buffer.index(), uri)),
            Source::Uri(_) | Source::Bin => None,
        })
        .collect::<Result<Vec<_>, _>>()?;
    files.sort();
    files.dedup();
    Ok(files)
}

/// The file a buffer URI other than `data:` names, relative to the document.
fn external_file(index: usize, uri: &str) -> Result<String, GltfImportError> {
    percent_decode(uri)
        .ok_or_else(|| GltfImportError::Buffer { index, problem: format!("has a malformed URI {uri:?}") })
}

/// The part of a `data:` URI after the scheme: `[<media type>];base64,<payload>`. Exporters only
/// write base64 payloads.
fn decode_data_uri(uri: &str) -> Option<Vec<u8>> {
    let (header, payload) = uri.split_once(',')?;
    if !header.ends_with(";base64") {
        return None;
    }
    let sextet = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let payload = payload.trim_end_matches('=').as_bytes();
    let mut out = Vec::with_capacity(payload.len() * 3 / 4);
    let (mut bits, mut pending) = (0u32, 0);
    for &c in payload {
        bits = (bits << 6) | u32::from(sextet(c)?);
        pending += 6;
        if pending >= 8 {
            pending -= 8;
            out.push((bits >> pending) as u8);
            bits &= (1 << pending) - 1;
        }
    }
    // A lone trailing character (length 1 mod 4) can't encode a byte.
    (pending < 6).then_some(out)
}

/// Decodes `%XX` escapes: glTF URIs follow RFC 3986, so a space in a file name arrives as `%20`.
fn percent_decode(uri: &str) -> Option<String> {
    let mut out = Vec::with_capacity(uri.len());
    let mut bytes = uri.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let hex = [bytes.next()?, bytes.next()?];
            out.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            out.push(byte);
        }
    }
    String::from_utf8(out).ok()
}

/// Anime character parameters authored as glTF material extras. Unknown keys are ignored,
/// because Blender exports every custom property on the material.
#[derive(Debug, Default, Deserialize)]
struct MaterialExtras {
    #[serde(default, deserialize_with = "linear_rgba")]
    shade_color: Option<[f32; 4]>,
    #[serde(default, deserialize_with = "linear_rgba")]
    outline_color: Option<[f32; 4]>,
    /// `[light-split threshold, softness, rim strength, outline width]`, as the sample
    /// mannequin carries them.
    character_shading: Option<[f32; 4]>,
    /// The depth-offset rim's settings (M1 C5), any of them.
    #[serde(default)]
    rim: RimExtras,
    /// Per region from region 0: `[rim strength, rim width, rim overlap]` scales (M1 C5).
    #[serde(default)]
    rim_regions: Vec<[f32; 3]>,
}

/// The `rim` material extra: any of [`Rim`](sapphire_assets::material::Rim)'s settings. Its
/// strength wins over `character_shading`'s.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RimExtras {
    width: Option<f32>,
    strength: Option<f32>,
    threshold: Option<f32>,
    fresnel: Option<f32>,
    light_gate: Option<f32>,
    back_light: Option<f32>,
}

/// Accepts RGB (opaque) or RGBA, since Blender color properties can be either.
fn linear_rgba<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<[f32; 4]>, D::Error> {
    match Vec::<f32>::deserialize(deserializer)?[..] {
        [r, g, b] => Ok(Some([r, g, b, 1.0])),
        [r, g, b, a] => Ok(Some([r, g, b, a])),
        ref other => Err(D::Error::invalid_length(other.len(), &"3 (RGB) or 4 (RGBA) numbers")),
    }
}

/// Mesh `extras` the importer reads: Blender's shape key names.
#[derive(Debug, Default, Deserialize)]
struct MeshExtras {
    #[serde(default, rename = "targetNames")]
    target_names: Vec<String>,
}

/// Geometry and animation use the same weight vector for every primitive of a mesh.
pub(crate) fn morph_target_count(mesh: &Mesh<'_>) -> Result<usize, GltfImportError> {
    let mut counts = mesh.primitives().map(|primitive| primitive.morph_targets().len());
    let count = counts.next().unwrap_or(0);
    if counts.any(|other| other != count) {
        return Err(GltfImportError::TargetCount { mesh: describe(mesh.name(), Some(mesh.index())) });
    }
    Ok(count)
}

/// The names `mesh`'s extras give its morph targets, by index.
pub(crate) fn morph_target_names(mesh: &Mesh<'_>) -> Result<Vec<String>, GltfImportError> {
    let Some(raw) = mesh.extras().as_ref() else { return Ok(Vec::new()) };
    // Extras can hold any JSON. Only an object can provide targetNames.
    if !raw.get().trim_start().starts_with('{') {
        return Ok(Vec::new());
    }
    serde_json::from_str::<MeshExtras>(raw.get()).map(|extras| extras.target_names).map_err(|source| {
        GltfImportError::TargetNames { mesh: describe(mesh.name(), Some(mesh.index())), source }
    })
}

/// The name morph target `k` of `mesh` is imported (and merged) under: its name from the
/// mesh's extras (`names`, [`morph_target_names`]), or `<mesh>/<k>`.
pub(crate) fn morph_target_name(mesh: &Mesh<'_>, names: &[String], k: usize) -> String {
    names.get(k).cloned().unwrap_or_else(|| {
        format!("{}/{k}", mesh.name().map_or_else(|| format!("#{}", mesh.index()), str::to_owned))
    })
}

/// One merged default, or one node of a mesh whose instances may animate independently.
struct MorphInstance {
    default: u32,
    node: Option<usize>,
    target: usize,
}

struct Builder<'a> {
    buffers: &'a [Vec<u8>],
    mesh: ImportedMesh,
    /// glTF material index (`None` = the default material) → cooked material slot.
    materials: HashMap<Option<usize>, u32>,
    /// Slot names by glTF material index.
    slot_names: Vec<String>,
    skeleton: Option<Skeleton>,
    /// Morph target name → index into `mesh.morph_targets`.
    targets: HashMap<String, usize>,
    /// Authored names of all selected-scene targets, including those imported later.
    reserved_targets: std::collections::HashSet<String>,
    /// Per selected-scene node and morph target index, its merged target.
    targets_of_node: HashMap<(usize, usize), u32>,
    /// Per glTF mesh and morph target index, each merged default or independent node.
    instances: HashMap<(usize, usize), Vec<MorphInstance>>,
    /// A selected node's weight channel makes every selected instance of its mesh independent.
    animated_morph_meshes: std::collections::HashSet<usize>,
    budget: MeshBudget,
    /// In `mesh.morph_targets`, all together.
    morph_deltas: usize,
}

/// A primitive's attributes, read and transformed into the mesh's space.
struct PrimitiveData {
    positions: Vec<Vec3>,
    /// Transformed and normalized.
    normals: Option<Vec<Vec3>>,
    /// As the file stores them, for morph targets' normal deltas.
    source_normals: Option<Vec<Vec3>>,
    uvs: Option<Vec<[f32; 2]>>,
    colors: Option<Vec<[u8; 3]>>,
    material_ids: Option<Vec<MaterialId>>,
    /// Normalized.
    outline_normals: Option<Vec<Vec3>>,
}

impl Builder<'_> {
    fn add_primitive(
        &mut self,
        nodes: &[SceneNode],
        visit: usize,
        node: &Node<'_>,
        mesh: &Mesh<'_>,
        primitive: &Primitive<'_>,
    ) -> Result<(), GltfImportError> {
        let at = PrimitiveRef::new(mesh, primitive);
        if primitive.mode() != Mode::Triangles {
            return Err(GltfImportError::UnsupportedMode { at, mode: primitive.mode() });
        }
        let buffers = self.buffers;
        let get_buffer = |buffer: ::gltf::Buffer<'_>| buffers.get(buffer.index()).map(Vec::as_slice);
        let reader = primitive.reader(get_buffer);
        let skin = node.skin().filter(|_| self.skeleton.is_some());
        // Skinned vertices stay in bind space (glTF ignores the skinned node's transform).
        let transform = if skin.is_some() { Mat4::IDENTITY } else { nodes[visit].world };
        let linear = Mat3::from_mat4(transform);
        if linear.determinant() == 0.0 {
            return Err(GltfImportError::DegenerateTransform { at, node: node.index() });
        }
        let normal_matrix = linear.inverse().transpose();
        if !normal_matrix.is_finite() {
            return Err(GltfImportError::DegenerateTransform { at, node: node.index() });
        }

        let Some(position_accessor) = primitive.get(&Semantic::Positions) else {
            return Err(GltfImportError::MissingPositions { at });
        };
        check_accessor(&at, "POSITION", &position_accessor, &accessors::FLOAT_VEC3, buffers)?;
        let vertex_count = position_accessor.count();
        within_budget(&at, "vertices", vertex_count, self.budget.vertices)?;
        let Some(positions) = reader.read_positions() else {
            return Err(GltfImportError::UnreadableAccessor { at, semantic: "POSITION".into() });
        };
        let positions: Vec<Vec3> = positions.map(|p| transform.transform_point3(Vec3::from(p))).collect();
        if let Some(vertex) = positions.iter().position(|position| !position.is_finite()) {
            let position = positions[vertex].to_array();
            return Err(GltfImportError::NonFinitePosition { at, vertex, position });
        }
        let attributes = Attributes { at: &at, buffers, vertex_count };
        let transform_normal = |n: Vec3| (normal_matrix * n).normalize_or(Vec3::Y);
        let source_normals =
            attributes.read("NORMAL", primitive.get(&Semantic::Normals), &accessors::FLOAT_VEC3, |_| {
                reader.read_normals().map(|iter| iter.map(Vec3::from).collect::<Vec<_>>())
            })?;
        let normals = if let Some(source) = &source_normals {
            let mut normals = Vec::with_capacity(source.len());
            for (vertex, &normal) in source.iter().enumerate() {
                let transformed = normal_matrix * normal;
                if !normal.is_finite() || !transformed.is_finite() {
                    return Err(GltfImportError::NonFiniteNormal { at, vertex });
                }
                normals.push(transformed.normalize_or(Vec3::Y));
            }
            Some(normals)
        } else {
            None
        };
        let data = PrimitiveData {
            normals,
            source_normals,
            uvs: attributes.read(
                "TEXCOORD_0",
                primitive.get(&Semantic::TexCoords(0)),
                &accessors::TEX_COORD,
                |_| reader.read_tex_coords(0).map(|iter| iter.into_f32().collect()),
            )?,
            colors: attributes.read(
                "COLOR_0",
                primitive.get(&Semantic::Colors(0)),
                &accessors::COLOR,
                |_| reader.read_colors(0).map(|iter| iter.into_rgba_f32().map(vertex_color).collect()),
            )?,
            material_ids: read_material_ids(&attributes, primitive, &get_buffer)?,
            outline_normals: read_outline_normals(&attributes, primitive, &get_buffer)?
                .map(|normals| normals.into_iter().map(transform_normal).collect()),
            positions,
        };

        let index_count = match primitive.indices() {
            Some(accessor) => {
                check_accessor(&at, "indices", &accessor, &accessors::INDICES, buffers)?;
                accessor.count()
            }
            None => vertex_count,
        };
        let total_indices = self.mesh.indices.len().saturating_add(index_count);
        within_budget(&at, "indices", total_indices, self.budget.indices)?;
        let mut indices: Vec<u32> = match (primitive.indices(), reader.read_indices()) {
            (_, Some(iter)) => iter.into_u32().collect(),
            (Some(_), None) => {
                return Err(GltfImportError::UnreadableAccessor {
                    at: at.clone(),
                    semantic: "indices".into(),
                });
            }
            (None, None) => {
                (0..u32::try_from(vertex_count).map_err(|_| GltfImportError::TooLarge)?).collect()
            }
        };
        if !indices.len().is_multiple_of(3) {
            return Err(GltfImportError::NotTriangles { at: at.clone(), count: indices.len() });
        }
        if let Some(&index) = indices.iter().find(|&&i| i as usize >= vertex_count) {
            return Err(GltfImportError::IndexOutOfRange { at: at.clone(), index, vertex_count });
        }
        // Flat shading needs a vertex per face corner.
        let new_vertices = if data.normals.is_some() { vertex_count } else { indices.len() };
        within_budget(&at, "vertices", self.mesh.vertices.len() + new_vertices, self.budget.vertices)?;

        // A negative determinant mirrors the geometry, which turns counter-clockwise front
        // faces clockwise; swap two corners to restore the winding (glTF 2.0 §3.7.4). A node's transform is
        // affine, so its linear part's determinant is the whole one's, and `Mat3`'s is the same on every architecture.
        let mirrored = Mat3::from_mat4(transform).determinant() < 0.0;
        if mirrored {
            for triangle in indices.as_chunks_mut::<3>().0 {
                triangle.swap(1, 2);
            }
        }
        let triangles = indices.as_chunks::<3>().0;
        if let Some(ids) = &data.material_ids {
            let corner_ids = |triangle: &[u32; 3]| triangle.map(|i| ids[i as usize].get());
            if let Some((triangle, corners)) =
                triangles.iter().map(corner_ids).enumerate().find(|(_, [a, b, c])| a != b || b != c)
            {
                return Err(GltfImportError::MixedMaterialIds { at: at.clone(), triangle, ids: corners });
            }
        }

        // `sources[i]` is the primitive vertex that new vertex `i` comes from, and `normals[i]`
        // its shading normal.
        let (sources, normals): (Vec<u32>, std::borrow::Cow<'_, [Vec3]>) = match &data.normals {
            Some(normals) => ((0..vertex_count as u32).collect(), normals.as_slice().into()),
            None => {
                // Flat shading needs a normal per face corner, so the primitive is unwelded.
                let mut sources = Vec::with_capacity(3 * triangles.len());
                let mut normals = Vec::with_capacity(3 * triangles.len());
                for &[a, b, c] in triangles {
                    let [pa, pb, pc] = [a, b, c].map(|i| data.positions[i as usize]);
                    let normal = (pb - pa).cross(pc - pa).normalize_or(Vec3::Y);
                    sources.extend([a, b, c]);
                    normals.extend([normal; 3]);
                }
                (sources, normals.into())
            }
        };

        let base = u32::try_from(self.mesh.vertices.len()).map_err(|_| GltfImportError::TooLarge)?;
        let first_index = u32::try_from(self.mesh.indices.len()).map_err(|_| GltfImportError::TooLarge)?;
        for (&source, &normal) in sources.iter().zip(normals.iter()) {
            let s = source as usize;
            let outline = data.outline_normals.as_ref().map_or(normal, |outline| outline[s]);
            self.mesh.vertices.push(Vertex {
                position: data.positions[s].to_array(),
                normal: normal.to_array(),
                outline_normal: outline.to_array(),
                uv: data.uvs.as_ref().map_or([0.0; 2], |uvs| uvs[s]),
                color: data.colors.as_ref().map_or(VERTEX_COLOR_NEUTRAL, |colors| colors[s]),
                flags: data
                    .material_ids
                    .as_ref()
                    .map_or(VertexFlags::NONE, |ids| VertexFlags::with_material_id(ids[s])),
            });
        }
        let authored = data.outline_normals.is_some();
        self.mesh.authored_outline.extend(std::iter::repeat_n(authored, sources.len()));
        if data.normals.is_some() {
            self.mesh.indices.extend(indices.iter().map(|i| base + i));
        } else {
            self.mesh.indices.extend((0..sources.len() as u32).map(|i| base + i));
        }
        u32::try_from(self.mesh.indices.len()).map_err(|_| GltfImportError::TooLarge)?;

        if let Some(skeleton) = self.skeleton.as_mut() {
            let weights = match &skin {
                Some(skin) => read_weights(
                    &attributes,
                    primitive,
                    &reader,
                    &skeleton.skin_binds[&skin.index()],
                    self.budget.influence_sets,
                )?,
                None => vec![SkinWeights::rigid(skeleton.rigid_bind(nodes, visit)?); vertex_count],
            };
            skeleton.weights.extend(sources.iter().map(|&s| weights[s as usize]));
        }
        self.add_morph_targets(
            node,
            mesh,
            primitive,
            &get_buffer,
            &data,
            transform,
            &sources,
            base,
            &attributes,
        )?;

        let index_count = u32::try_from(self.mesh.indices.len()).map_err(|_| GltfImportError::TooLarge)?;
        let material = self.material_slot(&primitive.material())?;
        self.mesh.lods[0].submeshes.push(Submesh {
            first_index,
            index_count: index_count - first_index,
            material,
        });
        Ok(())
    }

    /// Adds the primitive's morph targets' deltas for its new vertices (`base..`, from
    /// `sources`), merging targets by name.
    #[expect(clippy::too_many_arguments, reason = "one primitive's state, used once")]
    fn add_morph_targets<'a, 's, F>(
        &mut self,
        node: &Node<'_>,
        mesh: &Mesh<'_>,
        primitive: &Primitive<'a>,
        get_buffer: &F,
        data: &PrimitiveData,
        transform: Mat4,
        sources: &[u32],
        base: u32,
        attributes: &Attributes<'_>,
    ) -> Result<(), GltfImportError>
    where
        F: Clone + Fn(::gltf::Buffer<'a>) -> Option<&'s [u8]>,
    {
        let at = attributes.at;
        let targets: Vec<_> = primitive.morph_targets().collect();
        if targets.is_empty() {
            return Ok(());
        }
        let names = morph_target_names(mesh)?;
        let defaults = node.weights().or(mesh.weights()).unwrap_or_default();
        let linear = Mat3::from_mat4(transform);
        let normal_matrix = linear.inverse().transpose();
        // The names of the targets this primitive has written to.
        let mut used = Vec::with_capacity(targets.len());
        for (k, target) in targets.into_iter().enumerate() {
            let read = |what: &str, accessor: Option<Accessor<'a>>| {
                attributes.read(
                    &format!("morph target {k} {what}"),
                    accessor,
                    &accessors::FLOAT_VEC3,
                    |accessor| {
                        ::gltf::accessor::Iter::<[f32; 3]>::new(accessor, get_buffer.clone())
                            .map(|iter| iter.collect::<Vec<_>>())
                    },
                )
            };
            let positions = read("POSITION", target.positions())?;
            let normal_deltas = read("NORMAL", target.normals())?;
            for (semantic, values) in [("POSITION", &positions), ("NORMAL", &normal_deltas)] {
                if let Some(vertex) = values
                    .as_ref()
                    .and_then(|values| values.iter().position(|v| !v.iter().all(|c| c.is_finite())))
                {
                    return Err(GltfImportError::NonFiniteMorph {
                        at: at.clone(),
                        target: k,
                        semantic,
                        vertex,
                    });
                }
            }
            let name = morph_target_name(mesh, &names, k);
            // Two of one primitive's targets under one name would move the same vertices twice.
            if used.contains(&name) {
                return Err(GltfImportError::DuplicateMorphTarget { at: at.clone(), name });
            }
            let target = self.morph_target(node, mesh, k, &name, defaults.get(k).copied().unwrap_or(0.0));
            self.targets_of_node.insert((node.index(), k), target as u32);
            used.push(name);
            for (offset, &source) in sources.iter().enumerate() {
                let s = source as usize;
                let position = positions.as_ref().map_or(Vec3::ZERO, |p| linear * Vec3::from(p[s]));
                if !position.is_finite() {
                    return Err(GltfImportError::NonFiniteMorph {
                        at: at.clone(),
                        target: k,
                        semantic: "POSITION",
                        vertex: s,
                    });
                }
                // Normals are per face corner without a NORMAL attribute; they don't morph then.
                let normal = match (&data.normals, &data.source_normals, &normal_deltas) {
                    (Some(normals), Some(source_normals), Some(deltas)) => {
                        // The difference of the transformed, normalized full-weight and base
                        // normals: exact at full weight once the shader renormalizes.
                        let morphed = normal_matrix * (source_normals[s] + Vec3::from(deltas[s]));
                        if !morphed.is_finite() {
                            return Err(GltfImportError::NonFiniteMorph {
                                at: at.clone(),
                                target: k,
                                semantic: "NORMAL",
                                vertex: s,
                            });
                        }
                        morphed.normalize_or(normals[s]) - normals[s]
                    }
                    _ => Vec3::ZERO,
                };
                if position.abs().max_element() < MORPH_POSITION_EPSILON
                    && normal.abs().max_element() < MORPH_NORMAL_EPSILON
                {
                    continue;
                }
                self.morph_deltas += 1;
                within_budget(at, "morph deltas", self.morph_deltas, self.budget.morph_deltas)?;
                self.mesh.morph_targets[target].deltas.push(ImportedDelta {
                    vertex: base + offset as u32,
                    position: position.to_array(),
                    normal: normal.to_array(),
                });
            }
        }
        Ok(())
    }

    /// The merged target that morph target `k` (named `name`) of `mesh`, instanced by `node` at
    /// rest at `default`, adds its deltas to, made if there is none yet (see the module docs):
    /// the target its unanimated mesh's instances at that default share, else for the mesh's
    /// first instance the target of that name, else a target of its own. Instances of a mesh
    /// with selected-node weight animation each keep their own target across primitives.
    fn morph_target(
        &mut self,
        node: &Node<'_>,
        mesh: &Mesh<'_>,
        k: usize,
        name: &str,
        default: f32,
    ) -> usize {
        // `+ 0.0` makes -0 and 0 one default.
        let bits = (default + 0.0).to_bits();
        let instance_node = self.animated_morph_meshes.contains(&mesh.index()).then_some(node.index());
        let instances = self.instances.entry((mesh.index(), k)).or_default();
        if let Some(instance) =
            instances.iter().find(|seen| seen.default == bits && seen.node == instance_node)
        {
            return instance.target;
        }
        let name = if instances.is_empty() {
            name.to_owned()
        } else {
            // Different defaults or node animation need independent weights. Reuse this node's
            // target across its primitives, but keep it separate from the mesh's other instances.
            let node = node.name().map_or_else(|| format!("#{}", node.index()), str::to_owned);
            let split = format!("{name}@{node}");
            let mut unique = split.clone();
            for n in 2.. {
                if !self.targets.contains_key(&unique) && !self.reserved_targets.contains(&unique) {
                    break;
                }
                unique = format!("{split}#{n}");
            }
            unique
        };
        let target = *self.targets.entry(name.clone()).or_insert_with(|| {
            self.mesh.morph_targets.push(ImportedMorphTarget {
                name,
                default_weight: default,
                deltas: Vec::new(),
            });
            self.mesh.morph_targets.len() - 1
        });
        self.instances.entry((mesh.index(), k)).or_default().push(MorphInstance {
            default: bits,
            node: instance_node,
            target,
        });
        target
    }

    fn material_slot(&mut self, material: &Material<'_>) -> Result<u32, GltfImportError> {
        if let Some(&slot) = self.materials.get(&material.index()) {
            return Ok(slot);
        }
        let slot = u32::try_from(self.mesh.materials.len()).map_err(|_| GltfImportError::TooLarge)?;
        let name =
            material.index().map_or_else(|| DEFAULT_SLOT.to_owned(), |index| self.slot_names[index].clone());
        self.mesh.materials.push(ImportedMaterial { name, generated: generated_material(material)? });
        self.materials.insert(material.index(), slot);
        Ok(slot)
    }

    fn finish(mut self) -> Result<ImportedMesh, GltfImportError> {
        if self.mesh.indices.is_empty() {
            return Err(GltfImportError::NoGeometry);
        }
        self.mesh.lods[0].vertex_count =
            u32::try_from(self.mesh.vertices.len()).map_err(|_| GltfImportError::TooLarge)?;
        if let Some(skeleton) = self.skeleton {
            if skeleton.binds.len() > usize::from(u16::MAX) + 1 {
                return Err(GltfImportError::TooManyJoints);
            }
            self.mesh.skin = Some(ImportedSkin {
                joints: skeleton.joints,
                binds: skeleton.binds,
                weights: skeleton.weights,
            });
        }
        Ok(self.mesh)
    }
}

/// The custom attribute holding authored outline normals, without glTF's leading underscore
/// (`gltf` strips it).
const OUTLINE_NORMAL: &str = "OUTLINE_NORMAL";
/// The custom attribute holding per-vertex material IDs, likewise.
const MATERIAL_ID: &str = "MATERIAL_ID";

/// Fails if `found` of `what` is over `budget`.
fn within_budget(
    at: &PrimitiveRef,
    what: &'static str,
    found: usize,
    budget: usize,
) -> Result<(), GltfImportError> {
    if found > budget {
        return Err(GltfImportError::OverBudget { at: at.clone(), what, found, budget });
    }
    Ok(())
}

/// [`accessors::check`], naming the primitive and semantic the accessor belongs to.
fn check_accessor(
    at: &PrimitiveRef,
    semantic: &str,
    accessor: &Accessor<'_>,
    kind: &accessors::Kind,
    buffers: &[Vec<u8>],
) -> Result<(), GltfImportError> {
    accessors::check(accessor, kind, buffers).map_err(|fault| GltfImportError::Accessor {
        at: at.clone(),
        semantic: semantic.to_owned(),
        fault,
    })
}

/// One primitive's per-vertex accessors, which nothing reads until they pass these checks.
struct Attributes<'p> {
    at: &'p PrimitiveRef,
    buffers: &'p [Vec<u8>],
    /// `POSITION`'s count.
    vertex_count: usize,
}

impl Attributes<'_> {
    /// Reads a per-vertex attribute, if the primitive has it (`accessor`), once it can be read as
    /// `kind`, with an element per vertex. An accessor with no data (`read` gives nothing) is zeros.
    fn read<'a, T: Clone + Default>(
        &self,
        semantic: &str,
        accessor: Option<Accessor<'a>>,
        kind: &accessors::Kind,
        read: impl FnOnce(Accessor<'a>) -> Option<Vec<T>>,
    ) -> Result<Option<Vec<T>>, GltfImportError> {
        let Some(accessor) = accessor else {
            return Ok(None);
        };
        check_accessor(self.at, semantic, &accessor, kind, self.buffers)?;
        if accessor.count() != self.vertex_count {
            return Err(GltfImportError::AttributeCount {
                at: self.at.clone(),
                semantic: semantic.to_owned(),
                found: accessor.count(),
                expected: self.vertex_count,
            });
        }
        Ok(Some(read(accessor).unwrap_or_else(|| vec![T::default(); self.vertex_count])))
    }
}

/// The primitive's `_OUTLINE_NORMAL` attribute, untransformed, if it has one.
fn read_outline_normals<'a, 's, F>(
    attributes: &Attributes<'_>,
    primitive: &Primitive<'a>,
    get_buffer: &F,
) -> Result<Option<Vec<Vec3>>, GltfImportError>
where
    F: Clone + Fn(::gltf::Buffer<'a>) -> Option<&'s [u8]>,
{
    // Normalized signed integers decode as max(q / max, -1) (glTF 2.0 §3.11).
    fn snorm<T: Into<f32>>(values: [T; 3], max: f32) -> Vec3 {
        Vec3::from(values.map(|c| (c.into() / max).max(-1.0)))
    }
    let accessor = primitive.get(&Semantic::Extras(OUTLINE_NORMAL.to_owned()));
    attributes.read("_OUTLINE_NORMAL", accessor, &accessors::OUTLINE_NORMAL, |accessor| {
        match accessor.data_type() {
            DataType::I16 => ::gltf::accessor::Iter::<[i16; 3]>::new(accessor, get_buffer.clone())
                .map(|iter| iter.map(|v| snorm(v, 32767.0)).collect()),
            DataType::I8 => ::gltf::accessor::Iter::<[i8; 3]>::new(accessor, get_buffer.clone())
                .map(|iter| iter.map(|v| snorm(v, 127.0)).collect()),
            _ => ::gltf::accessor::Iter::<[f32; 3]>::new(accessor, get_buffer.clone())
                .map(|iter| iter.map(Vec3::from).collect()),
        }
    })
}

/// The primitive's `_MATERIAL_ID` attribute, if it has one.
fn read_material_ids<'a, 's, F>(
    attributes: &Attributes<'_>,
    primitive: &Primitive<'a>,
    get_buffer: &F,
) -> Result<Option<Vec<MaterialId>>, GltfImportError>
where
    F: Clone + Fn(::gltf::Buffer<'a>) -> Option<&'s [u8]>,
{
    let at = attributes.at;
    let accessor = primitive.get(&Semantic::Extras(MATERIAL_ID.to_owned()));
    let values: Option<Vec<f32>> =
        attributes.read("_MATERIAL_ID", accessor, &accessors::MATERIAL_ID, |accessor| {
            match accessor.data_type() {
                DataType::U8 => ::gltf::accessor::Iter::<u8>::new(accessor, get_buffer.clone())
                    .map(|iter| iter.map(f32::from).collect()),
                DataType::U16 => ::gltf::accessor::Iter::<u16>::new(accessor, get_buffer.clone())
                    .map(|iter| iter.map(f32::from).collect()),
                _ => ::gltf::accessor::Iter::<f32>::new(accessor, get_buffer.clone()).map(Iterator::collect),
            }
        })?;
    let Some(values) = values else {
        return Ok(None);
    };
    values
        .iter()
        .enumerate()
        .map(|(vertex, &value)| {
            // Whole numbers only: an ID can't blend, and a fraction means the attribute holds
            // something else.
            let id = (value.fract() == 0.0 && (0.0..f32::from(MATERIAL_IDS)).contains(&value))
                .then(|| MaterialId::new(value as u8))
                .flatten();
            id.ok_or_else(|| GltfImportError::MaterialIdOutOfRange { at: at.clone(), vertex, value })
        })
        .collect::<Result<_, _>>()
        .map(Some)
}

/// Every vertex's influences from all `JOINTS_n`/`WEIGHTS_n` sets, as palette entries through
/// `binds` (the skin's joints' entries), reduced to the four heaviest.
fn read_weights<'a, 's, F>(
    attributes: &Attributes<'_>,
    primitive: &Primitive<'a>,
    reader: &::gltf::mesh::Reader<'a, 's, F>,
    binds: &[u16],
    influence_sets: usize,
) -> Result<Vec<SkinWeights>, GltfImportError>
where
    F: Clone + Fn(::gltf::Buffer<'a>) -> Option<&'s [u8]>,
{
    let (at, vertex_count) = (attributes.at, attributes.vertex_count);
    let mut influences = Vec::new();
    for set in 0.. {
        let Some(joints) = primitive.get(&Semantic::Joints(set)) else { break };
        let sets = (set as usize + 1).saturating_mul(vertex_count);
        within_budget(at, "vertices × JOINTS sets", sets, influence_sets)?;
        let (joints_name, weights_name) = (format!("JOINTS_{set}"), format!("WEIGHTS_{set}"));
        let weights = primitive.get(&Semantic::Weights(set)).ok_or_else(|| {
            GltfImportError::UnreadableAccessor { at: at.clone(), semantic: weights_name.clone() }
        })?;
        let mut joints = attributes
            .read(&joints_name, Some(joints), &accessors::JOINTS, |_| {
                reader.read_joints(set).map(|iter| iter.into_u16().collect::<Vec<_>>())
            })?
            .expect("an accessor that's there reads or fails");
        let weights = attributes
            .read(&weights_name, Some(weights), &accessors::WEIGHTS, |_| {
                reader.read_weights(set).map(|iter| iter.into_f32().collect::<Vec<_>>())
            })?
            .expect("an accessor that's there reads or fails");
        for (vertex, (joints, weights)) in joints.iter_mut().zip(&weights).enumerate() {
            for (joint, &weight) in joints.iter_mut().zip(weights) {
                // Exporters pad unused slots with weight 0 and any joint; only real ones count.
                if weight.is_nan() || weight <= 0.0 {
                    continue;
                }
                *joint = *binds.get(usize::from(*joint)).ok_or_else(|| GltfImportError::JointOutOfRange {
                    at: at.clone(),
                    vertex,
                    joint: *joint,
                    joints: binds.len(),
                })?;
            }
        }
        influences.push((joints, weights));
    }
    // A skin has at least one joint (`Skeleton::build` checks), whose entry takes unweighted
    // vertices.
    let fallback = SkinWeights::rigid(binds.first().copied().unwrap_or(0));
    let mut scratch = Vec::new();
    Ok((0..vertex_count)
        .map(|vertex| {
            let weights = influences
                .iter()
                .flat_map(|(joints, weights)| joints[vertex].into_iter().zip(weights[vertex]));
            SkinWeights::strongest_with_scratch(weights, &mut scratch).unwrap_or(fallback)
        })
        .collect())
}

/// glTF `COLOR_0` is linear, as the cooked vertex color's data channels are. Alpha is unused.
fn vertex_color([r, g, b, _]: [f32; 4]) -> [u8; 3] {
    [unorm8(r), unorm8(g), unorm8(b)]
}

/// Every material's slot name, by glTF material index ([`import::slot_names`]).
fn slot_names(document: &Document) -> Vec<String> {
    let names: Vec<Option<&str>> = document.materials().map(|material| material.name()).collect();
    import::slot_names(&names)
}

/// A glTF material's `alphaMode` and `alphaCutoff`.
pub(crate) fn alpha_mode(material: &Material<'_>) -> Result<AlphaMode, GltfImportError> {
    Ok(match material.alpha_mode() {
        ::gltf::material::AlphaMode::Opaque => AlphaMode::Opaque,
        ::gltf::material::AlphaMode::Mask => {
            let cutoff = material.alpha_cutoff().unwrap_or(0.5);
            // A cutoff above 1 cuts even alpha 1; clamping would silently retain those texels.
            if !(0.0..=1.0).contains(&cutoff) {
                return Err(GltfImportError::AlphaCutoff {
                    material: describe(material.name(), material.index()),
                    cutoff,
                });
            }
            AlphaMode::Mask { cutoff }
        }
        ::gltf::material::AlphaMode::Blend => AlphaMode::Blend,
    })
}

/// The anime character material a glTF material describes.
fn generated_material(material: &Material<'_>) -> Result<AnimeCharacterMaterial, GltfImportError> {
    let mut generated = AnimeCharacterMaterial {
        base_color: material.pbr_metallic_roughness().base_color_factor(),
        alpha: alpha_mode(material)?,
        double_sided: material.double_sided(),
        ..AnimeCharacterMaterial::default()
    };
    let Some(raw) = material.extras() else {
        return Ok(generated);
    };
    let invalid = |source| GltfImportError::MaterialExtras {
        material: describe(material.name(), material.index()),
        source,
    };
    let value: serde_json::Value = serde_json::from_str(raw.get()).map_err(invalid)?;
    apply_material_extras(&mut generated, value).map_err(invalid)?;
    Ok(generated)
}

/// Sets what material extras `value` hold on `generated` (see the [module docs](self)): the glTF
/// material's extras, or an FBX material's user properties as the FBX importer gathers them (M6 C13).
/// glTF recommends, but doesn't require, extras to be an object; anything else can't carry material
/// parameters, and sets nothing.
pub(crate) fn apply_material_extras(
    generated: &mut AnimeCharacterMaterial,
    value: serde_json::Value,
) -> Result<(), serde_json::Error> {
    if !value.is_object() {
        return Ok(());
    }
    let extras = MaterialExtras::deserialize(value)?;
    let rgb = |[r, g, b, _]: [f32; 4]| [r, g, b];
    let region = &mut generated.regions[0];
    if let Some(shade_color) = extras.shade_color {
        region.shade_color = rgb(shade_color);
    }
    if let Some(outline_color) = extras.outline_color {
        region.outline_color = rgb(outline_color);
    }
    if let Some([threshold, softness, rim, outline_width]) = extras.character_shading {
        generated.light_split.threshold = threshold;
        generated.light_split.softness = softness;
        generated.rim.strength = rim;
        generated.outline.width = outline_width;
    }
    let RimExtras { width, strength, threshold, fresnel, light_gate, back_light } = extras.rim;
    let rim = &mut generated.rim;
    for (field, value) in [
        (&mut rim.width, width),
        (&mut rim.strength, strength),
        (&mut rim.threshold, threshold),
        (&mut rim.fresnel, fresnel),
        (&mut rim.light_gate, light_gate),
        (&mut rim.back_light, back_light),
    ] {
        if let Some(value) = value {
            *field = value;
        }
    }
    if !extras.rim_regions.is_empty() {
        let first = generated.regions[0];
        generated.regions = extras
            .rim_regions
            .iter()
            .map(|&[rim_strength, rim_width, rim_overlap]| CharacterRegion {
                rim_strength,
                rim_width,
                rim_overlap,
                ..first
            })
            .collect();
    }
    Ok(())
}

fn describe(name: Option<&str>, index: Option<usize>) -> String {
    match (name, index) {
        (Some(name), _) => format!("{name:?}"),
        (None, Some(index)) => format!("#{index}"),
        (None, None) => "(default)".to_owned(),
    }
}

mod accessors;
#[cfg(test)]
mod malformed_tests;
#[cfg(test)]
mod tests;
