//! FBX importer for `.fbx` files (M1 A10), through ufbx (`ufbx` 0.11, the C library 0.23).
//!
//! Imports to the same [`ImportedMesh`] as the [glTF importer](crate::import::gltf) does: a scene
//! exported from Blender as both FBX and glTF imports to the same mesh, which the tests check on
//! fixtures exported both ways (`tools/blender/fbx_fixtures.py`). Everything downstream (the
//! outline and foliage bakes, LODs, packing) is shared.
//!
//! - **Space.** ufbx converts the scene on load to engine object space, glTF's: +Y up, meters,
//!   right-handed, assets facing +Z. It folds the axis and unit conversion into the top-level
//!   nodes' transforms (`AdjustTransforms`), so geometry stays as authored, and the ×100 scale
//!   Blender puts on every top-level object to make up for its centimeter unit cancels out: a
//!   Blender export's skeleton comes out in meters with unit scales. A file authored in
//!   centimeters keeps its numbers under a 0.01 scale on its top-level nodes. A left-handed file
//!   is mirrored in Z, with its faces' winding turned so they stay front-facing. Geometric
//!   transforms (3ds Max's object offsets) are part of each mesh's geometry-to-world matrix, and
//!   Maya's segment scale compensation is turned into plain inheritance.
//! - **Flattening.** Every node with a mesh, in depth-first order of the scene, children in file
//!   order, adds its mesh in the node's geometry-to-world space: positions by the matrix, normals
//!   by its inverse transpose. Mirrored transforms flip the triangle winding. A mesh two nodes
//!   share is added twice. Polygons are triangulated by ufbx (ear clipping, so concave polygons
//!   come out right); faces of fewer than three corners (points, lines) are skipped.
//! - **Materials.** FBX gives each node instance its own materials, which faces index. Each
//!   material a node instance uses is one submesh of it, named after the material the way glTF's
//!   slots are (`import::slot_names`: its name, `<name>#<index>` when two share one, `#default` for
//!   faces without). Each slot holds a generated [`AnimeCharacterMaterial`], as glTF's do: the
//!   material's base (diffuse) color times its factor is its base color and the material's opacity
//!   its alpha, blended below 1. A texture connected to the color takes the color's place, as in the
//!   programs that write FBX, so the factor alone is the base color then. A material that says it is
//!   double-sided (ufbx's feature, from 3ds Max's glTF material) is drawn on both sides (M1 C8), but
//!   Blender's FBX says nothing of it, though its glTF does; everything else keeps its default.
//!   Textures are left out of generated materials, as glTF's are: they are separate sources, which
//!   `extract-materials` binds in documents ([`crate::extract`]), from files the FBX names relative to
//!   itself or images it embeds. A texture on the transparency isn't read, since FBX doesn't say
//!   whether it cuts out or blends, and `check`'s `fbx-transparency-texture` names it.
//!   Blender writes its Principled BSDF as FBX Phong in a fixed way, which
//!   is read back as such. A material's user properties (Maya's extra attributes, Blender's custom properties)
//!   named as glTF's material extras (`shade_color`, `outline_color`, `character_shading`,
//!   `rim_regions`, and since FBX properties don't nest, `rim_<setting>` for the `rim` extra's
//!   setting) are those extras (M6 C13, [`apply_user_properties`]), read by the glTF importer's own
//!   reader: a number as a number, a vector or colour as an array of three (a colour with alpha
//!   four), a string holding a JSON array as that array. Every other user property is left unread,
//!   as glTF's unknown extras are. One named as an extra that can't be read as it (Blender's FBX
//!   export writes a property group or an array of arrays as Python's text) keeps the setting's
//!   default, and `check`'s `fbx-material-property` names it.
//! - **Vertices.** FBX stores attributes per face corner; corners of one vertex whose normal,
//!   texture coordinates, colors, material ID and outline normal all agree become one vertex.
//!   Missing normals are replaced by flat face normals, as glTF's are. Sets are found by name
//!   (M6 C13), wherever they stand in the mesh's lists:
//!   - **Texture coordinates** are the first UV set not named [`OUTLINE_NORMAL_SET`], with V
//!     flipped (FBX's V runs up the image, glTF's and the engine's down). Further UV sets (a
//!     lightmap's) are ignored, as glTF's `TEXCOORD_1` is: cooked meshes carry one.
//!   - **The data color** (R ambient occlusion, G outline-width scale, B outline Z-offset scale;
//!     alpha ignored) is the color set [`DATA_COLOR_SET`], else the first color set not named
//!     [`MATERIAL_ID_SET`], taken as stored: data, with no transfer function, as glTF's linear
//!     `COLOR_0` is. Blender's FBX exporter converts colors to sRGB unless told otherwise (Vertex
//!     Colors: Linear), so data painted there belongs in a float color attribute exported linear.
//!   - **Material IDs** are the color set [`MATERIAL_ID_SET`]'s red channel in sevenths, glTF's
//!     `_MATERIAL_ID`: within [`MATERIAL_ID_TOLERANCE`] of `k / 7` is ID `k`, anything else an
//!     error, and so is a triangle whose corners hold two IDs. Without the set every vertex has ID 0.
//!   - **Outline normals** are the UV set [`OUTLINE_NORMAL_SET`], glTF's `_OUTLINE_NORMAL`: each
//!     corner's direction in the normals' space, octahedrally encoded in -1 to 1 and taken as stored
//!     (no V flip), turned as normals are, and mirrored as ufbx mirrors a left-handed file's
//!     normals (it mirrors geometry, not UV sets). A value outside -1 to 1 is an error. Without the
//!     set the cook bakes them.
//!
//!   Tangents and further color sets are ignored: cooked meshes carry none. `check`'s
//!   `fbx-set-name` warns of a set whose name is near one of these but not it, and `fbx-srgb-ids` of
//!   IDs that an sRGB export of IDs 2 and 5 reads as (4 and 6, on the sevenths) ([`warnings`]).
//!
//! # Skins
//!
//! When any mesh in the scene has a skin deformer, the mesh gets one [`ImportedSkin`], as glTF's
//! does:
//!
//! - **Skeleton:** the bone of every skin cluster used, plus their ancestors (the scene's root
//!   node aside, which the conversion leaves at the identity), in depth-first order of the scene,
//!   so parents come first. Names are node names (`#<id>` for unnamed ones); the rest pose is each
//!   node's local transform from FBX's pre- and post-rotations and pivots, evaluated as ufbx does
//!   but in Rust (`curves::rest`), so a rig is the same bits on every architecture and a move may
//!   bake on it.
//! - **Palette:** a skinned mesh's vertices are placed in model space by its node's
//!   geometry-to-world matrix `G`, like a static mesh's, and each cluster becomes the entry
//!   (bone, `geometry_to_bone · G⁻¹`): the bone's world transform times that entry is FBX's own
//!   skinning matrix, so the mesh deforms exactly as the file says whatever pose it was bound in,
//!   and stands where the file shows it. Entries repeat once per (joint, matrix).
//! - **In Rust, as ufbx does it:** each node's world rest (`curves::rest_world`), its geometric
//!   transform (`curves::geometry_to_node`) and so `G`, and the geometric transform on a cluster's
//!   mesh-to-bone matrix, which is the file's own, so a mesh's vertices and palette are the same
//!   bits on every architecture. ufbx still triangulates a polygon in C, choosing its diagonals by
//!   comparing positions, which a fused multiply-add could tip only on a polygon that is nearly
//!   degenerate; and a cluster whose file holds no mesh-to-bone matrix gets one ufbx inverts in C.
//! - **Weights:** one skin deformer per mesh. The four heaviest influences are kept and
//!   renormalized, the rest dropped, and a vertex with no positive weight is bound wholly to the
//!   first cluster's entry. Every skin blends linearly: dual-quaternion weights are dropped.
//! - **Static parts of a skinned mesh** (meshes parented to a bone, props beside the character)
//!   are bound rigidly to their nearest ancestor joint, or to joint 0, as glTF's are.
//!
//! # Morph targets
//!
//! Each blend shape channel is a morph target named after the channel (Blender writes its shape
//! keys' names), merged with same-named targets of other meshes, as glTF's are; two targets of one
//! mesh with one name are an error. A single shape reaches weight 1 at its authored full weight. A channel with
//! in-between shapes (Maya's, at weights below its full shape's) makes a target of each beside its
//! full shape's (M6 C13), named after the shape (`<channel>@<percent>` for an unnamed one, the
//! percentage to two decimals), and each target's default is the weight FBX gives its shape at the
//! channel's weight ([`channel_split`]): the two shapes around it share it linearly, so the targets
//! sum to the channel's piecewise shape. Clips drive them the same way ([`clips`]). Nothing else
//! does: an expression preset, a key pose or code weighting targets by name weights each on its
//! own, so one that means the channel at a weight names every target at its share, which
//! [`channel_split`] gives. Blender's per-vertex shape weights (a shape key's vertex group) scale
//! the offsets.
//! Position offsets take the node's linear transform. Normal offsets, where the file has them,
//! are added to each corner's normal, and the delta is the difference of the transformed,
//! normalized normals, as glTF's is. FBX offsets a vertex's normal, not a corner's: Blender
//! writes the change of each vertex's smooth normal, so at hard edges a corner turns as its
//! vertex does, which glTF's per-corner deltas don't. Vertices a target moves by less than
//! [`MORPH_POSITION_EPSILON`] and turns by less than [`MORPH_NORMAL_EPSILON`] are left out.
//!
//! Not imported here: animation, which [`clips`] samples from the same scene when a sidecar asks,
//! cameras, lights, NURBS, LOD groups, constraints and visibility. The importer reads the file
//! alone, never the files it names, so its bytes are its whole cache key.

use std::collections::{BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use glam::{DMat3, DMat4, DQuat, DVec3, DVec4};
use gltf::texture::WrappingMode;
use sapphire_assets::character_maps::{MATERIAL_IDS, MaterialId};
use sapphire_assets::material::{AlphaMode, AnimeCharacterMaterial};
use sapphire_assets::mesh::{Lod, SkinBind, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags};
use sapphire_assets::skeleton::{Joint, JointTransform, MAX_JOINTS};

use crate::cache::Stage;
use crate::color::unorm8;
use crate::import::gltf::{MORPH_NORMAL_EPSILON, MORPH_POSITION_EPSILON};
use crate::import::{DEFAULT_SLOT, Levels, WrappedTexture, lost_wrap, slot_names};
use crate::mesh::{
    ImportedDelta, ImportedMaterial, ImportedMesh, ImportedMorphTarget, ImportedSkin, SkinWeights,
};

pub mod clips;
pub mod curves;
mod levels;
#[cfg(test)]
pub(crate) mod tests;

/// This importer, as cache keys know it. The name carries ufbx's version, which a test keeps in
/// step with `Cargo.lock`: a ufbx upgrade can change what a file imports to. Bump the version
/// whenever import output changes for the same file.
///
/// 15: a texture on a shader's opacity takes the opacity's place.
/// 14: the opacity of FBX's own Lambert and Phong.
/// 13: a texture on a material's color takes the color's place.
/// 12: a cook with clips makes a joint of a node that moves only by its pivots, offsets, or pre- and
/// post-rotations.
/// 11: a cook with clips makes a joint of a node that moves only with a scale it doesn't inherit.
/// 10: retain finite influences alongside nonfinite weights.
/// 9: retain each authored level's vertex range.
/// 8: refuse ambiguous joint names across authored levels.
/// 7: measure authored levels on the surface at rest.
/// 6: honour a single shape's authored full weight.
/// 5: the anime data's sets by name (material IDs, the data color, outline normals, texture
/// coordinates past an outline set), material user properties as extras, and in-between shapes as
/// targets (M6 C13). A file with none of them imports to the same mesh as at 4.
/// 4: a joint's rest, every node's world rest and geometric transform, and so the vertices and the
/// palette, evaluated in Rust, as clips are, the same bits on every architecture (M6 A2).
/// 3: reject nonfinite morph deltas before noise filtering.
/// 2: generated materials take a material's double-sided feature (M1 C8).
pub const IMPORTER: Stage = Stage { name: "fbx (ufbx 0.11.5)", version: 15 };

/// The color set the data color is read from (the Blender add-on's name for its attribute).
pub const DATA_COLOR_SET: &str = "sapphire_data";
/// The color set material IDs are read from, in sevenths in its red channel: glTF's attribute's name.
pub const MATERIAL_ID_SET: &str = "_MATERIAL_ID";
/// The UV set outline normals are read from, octahedrally encoded: glTF's attribute's name.
pub const OUTLINE_NORMAL_SET: &str = "_OUTLINE_NORMAL";
/// How far from a seventh a [`MATERIAL_ID_SET`] value may be, in IDs: bytes are within 0.014 of one.
pub const MATERIAL_ID_TOLERANCE: f64 = 0.05;

/// Errors from importing an FBX file.
#[derive(Debug, thiserror::Error)]
pub enum FbxImportError {
    #[error("failed to read {}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// ufbx's message, which names what it couldn't read.
    #[error("not a readable FBX file: {0}")]
    Parse(String),
    #[error("mesh {mesh} has {count} skin deformers; a mesh may have one")]
    MultipleSkins { mesh: String, count: usize },
    #[error("mesh {mesh} has two blend shapes whose morph targets are both named {name:?}")]
    DuplicateMorphTarget { mesh: String, name: String },
    #[error(
        "mesh {mesh}: color set {MATERIAL_ID_SET} holds {value} at a corner, which is no material ID: its red \
         channel holds the ID in sevenths (ID k is k/7, bytes 0, 36, 73, …, 255), exported linear"
    )]
    MaterialId { mesh: String, value: f64 },
    #[error(
        "mesh {mesh}: a triangle's corners hold material IDs {ids:?} in color set {MATERIAL_ID_SET}; paint IDs \
         per face (on face corners), so a triangle's corners share one"
    )]
    MixedMaterialIds { mesh: String, ids: [u8; 3] },
    #[error(
        "mesh {mesh}: UV set {OUTLINE_NORMAL_SET} holds ({u}, {v}) at a corner, outside -1 to 1: it holds each \
         corner's outline normal octahedrally encoded in -1 to 1, not a texture's coordinates"
    )]
    OutlineNormal { mesh: String, u: f64, v: f64 },
    #[error("mesh {mesh} morph target {target:?} at vertex {vertex} isn't finite")]
    NonFiniteMorph { mesh: String, target: String, vertex: u32 },
    #[error("node {node}'s transform has no inverse")]
    DegenerateTransform { node: String },
    #[error("mesh {mesh} references bone {bone} outside the imported skeleton")]
    MissingBone { mesh: String, bone: String },
    #[error("the skeleton has more than {MAX_JOINTS} joints or 65536 palette entries")]
    TooManyJoints,
    #[error("the scene contains no triangles")]
    NoGeometry,
    #[error("the scene has more than u32::MAX vertices or indices")]
    TooLarge,
    #[error(
        "node {node} is level {group} of its level group but named for level {named}: name it `_LOD{group}`, or \
         move it to place {named} among the group's children"
    )]
    LevelConflict { node: String, group: u32, named: u32 },
    #[error(
        "level group {group} is inside level group {outer}: a level group's children are levels, so a group inside \
         one has no one level; take it out of {outer}, or make its children {outer}'s"
    )]
    NestedLevelGroup { group: String, outer: String },
}

pub use self::levels::{import_level, level_near_misses, mesh_levels};

/// Imports a `.fbx` file.
pub fn import(path: &Path) -> Result<ImportedMesh, FbxImportError> {
    let bytes = std::fs::read(path).map_err(|source| FbxImportError::Io { path: path.to_owned(), source })?;
    import_slice(&bytes)
}

/// Imports FBX bytes, binary or ASCII.
pub fn import_slice(bytes: &[u8]) -> Result<ImportedMesh, FbxImportError> {
    let scene = load(bytes, false, false)?;
    import_scene(&scene).map(|import| import.mesh)
}

/// Whether the mesh of `bytes` is skinned, so its cook writes a skeleton too: the importer's
/// skeleton exists exactly when a mesh instance has a skin with a cluster or, for a source that
/// cooks clips, a stack moves a node.
pub fn has_skeleton(bytes: &[u8], clips: bool) -> Result<bool, FbxImportError> {
    let scene = load(bytes, false, clips)?;
    let nodes = flatten(&scene);
    let skinned = nodes
        .iter()
        .filter_map(|visit| visit.node.mesh.as_deref().and_then(skin_of))
        .any(|skin| !skin.clusters.is_empty());
    let moved = || {
        let animated = clips::animated_nodes(&scene);
        nodes.iter().any(|visit| animated.binary_search(&visit.node.element.typed_id).is_ok())
    };
    Ok(skinned || (clips && moved()))
}

/// An FBX file as imported, with the textures each material slot's source material references:
/// what `extract-materials` binds.
#[derive(Clone, Debug)]
pub(crate) struct FbxImport {
    pub mesh: ImportedMesh,
    /// Per material slot of `mesh`.
    pub slots: Vec<SlotTextures>,
    /// First contributing blend channel and shape key per imported morph, for clip sampling.
    morph_channels: Vec<(u32, Option<usize>)>,
}

/// The textures a material slot's FBX material references, by the use the anime character family
/// has for them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SlotTextures {
    pub base_color: Option<FbxTexture>,
    pub normal: Option<FbxTexture>,
}

/// A texture an FBX material references.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FbxTexture {
    /// The image file's stem, or the texture's name when the file records no file name.
    pub name: String,
    /// The image file, relative to the FBX, `/`-separated, as the file records it; empty when
    /// it records none.
    pub file: String,
    /// The image's bytes when the FBX embeds them.
    pub embedded: Option<Vec<u8>>,
}

/// What `check` warns of in an FBX, its anime data (M6 C13) and its materials, one message each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FbxWarnings {
    /// `fbx-set-name`: each mesh's UV or color set whose name is near one the importer reads by name but isn't
    /// it, or is one of those names on the other kind of set, so its data is read as plain coordinates or
    /// colors, or not at all; naming the mesh, the set and the name to give it if it holds that data.
    pub set_names: Vec<String>,
    /// `fbx-material-property`: each material's user property named as an extra whose value can't be read as
    /// it ([`UnreadableProperty`]), so the setting keeps its default.
    pub material_properties: Vec<String>,
    /// `fbx-srgb-ids`: each mesh whose material IDs are all among 0, 4, 6 and 7, with a 4 or a 6: what IDs 2
    /// and 5 read as when the ID set was exported as sRGB, which no tolerance can tell apart.
    pub srgb_ids: Vec<String>,
    /// `fbx-transparency-texture`: each material with a texture on its transparency, which isn't read, so
    /// nothing is cut out or see-through where it says.
    pub transparency_textures: Vec<String>,
    /// `texture-wrap`: each material with a color or normal texture that is clamped where the UVs leave 0 to 1,
    /// since every material map repeats. FBX has no mirroring.
    pub wraps: Vec<String>,
}

/// What `check` warns of in FBX bytes (see [`FbxWarnings`]).
pub fn warnings(bytes: &[u8]) -> Result<FbxWarnings, FbxImportError> {
    let scene = load(bytes, false, false)?;
    // A name, folded to lowercase letters and digits, and the set it is near: (the name, whether it's a UV set).
    fn near(name: &str) -> Option<(&'static str, bool)> {
        let folded: String =
            name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
        if folded.contains("sapphiredata") {
            Some((DATA_COLOR_SET, false))
        } else if folded.contains("materialid") {
            Some((MATERIAL_ID_SET, false))
        } else if folded.contains("outlinenormal") {
            Some((OUTLINE_NORMAL_SET, true))
        } else {
            None
        }
    }
    let mut warnings = FbxWarnings::default();
    for mesh in scene.meshes.iter() {
        let mesh_name = name_of(&mesh.element);
        let sets = mesh
            .uv_sets
            .iter()
            .map(|set| (&*set.name, true))
            .chain(mesh.color_sets.iter().map(|set| (&*set.name, false)));
        for (name, uv) in sets {
            let Some((expected, expected_uv)) = near(name) else { continue };
            let kind = |uv: bool| if uv { "UV set" } else { "color set" };
            let (what, are) = match expected {
                DATA_COLOR_SET => ("the data color", "is"),
                MATERIAL_ID_SET => ("material IDs", "are"),
                _ => ("outline normals", "are"),
            };
            if uv != expected_uv {
                warnings.set_names.push(format!(
                    "mesh {mesh_name}: {what} {are} read from a {} named `{expected}`, not a {} (`{name}`), which \
                     is read as plain {}",
                    kind(expected_uv),
                    kind(uv),
                    if uv { "texture coordinates or not at all" } else { "colors or not at all" },
                ));
            } else if name != expected {
                warnings.set_names.push(format!(
                    "mesh {mesh_name}: {} `{name}` isn't read as {what}, which {are} read from a {} named exactly \
                     `{expected}`: if it holds {what}, rename it to `{expected}`",
                    kind(uv),
                    kind(expected_uv),
                ));
            }
        }
        if let Some(ids) = MeshSets::of(mesh).material_ids {
            let read: BTreeSet<u8> = ids
                .values
                .iter()
                .filter_map(|value| material_id(value.x, &mesh_name).ok())
                .map(|id| id.get())
                .collect();
            if read.iter().any(|id| [4, 6].contains(id)) && read.iter().all(|id| [0, 4, 6, 7].contains(id)) {
                let listed: Vec<String> = read.iter().map(u8::to_string).collect();
                warnings.srgb_ids.push(format!(
                    "mesh {mesh_name}: its material IDs are {}, which is what IDs 2 and 5 read as when \
                     `{MATERIAL_ID_SET}` is exported as sRGB: if you painted 2 or 5, export the set linear",
                    listed.join(", "),
                ));
            }
        }
    }
    for material in scene.materials.iter() {
        let material_name = name_of(&material.element);
        for UnreadableProperty { name, value } in
            apply_user_properties(&material.element, &mut AnimeCharacterMaterial::default())
        {
            let fix = if name == "rim" {
                "FBX properties don't nest, so write its settings as `rim_width`, `rim_strength` and so on, or \
                 export glTF for it"
                    .to_owned()
            } else {
                format!(
                    "export glTF for this setting, or write it as JSON: a number, a colour, or a string holding a \
                     JSON array, as `{name}` is in glTF"
                )
            };
            warnings.material_properties.push(format!(
                "material {material_name}: its user property `{name}` holds {value}, which can't be read as the \
                 `{name}` extra, so it keeps its default: {fix}"
            ));
        }
        let (pbr, own) = (&material.pbr, &material.fbx);
        let transparency = [&pbr.opacity, &own.transparency_color, &own.transparency_factor]
            .into_iter()
            .find_map(|map| map.texture.as_deref());
        if let Some(texture) = transparency {
            let texture = fbx_texture(texture).map_or_else(|| name_of(&texture.element), |image| image.name);
            warnings.transparency_textures.push(format!(
                "material {material_name}: the texture `{texture}` on its transparency isn't read, so nothing is \
                 cut out or see-through where the texture says: put it in the alpha of the base color's texture \
                 and set the material document's `alpha`, or export glTF"
            ));
        }
    }
    warnings.wraps = lost_wraps(&scene);
    Ok(warnings)
}

/// [`FbxWarnings::wraps`]. The mesh is read only if a texture is clamped, and a scene whose mesh doesn't import has
/// none: the cook refuses it with the reason.
fn lost_wraps(scene: &ufbx::Scene) -> Vec<String> {
    let textures: Vec<Vec<WrappedTexture>> =
        scene.materials.iter().map(|material| wrapped(material)).collect();
    if textures.iter().flatten().all(|(_, wrap)| *wrap == [WrappingMode::Repeat; 2]) {
        return Vec::new();
    }
    let Ok(FbxImport { mesh, .. }) = import_scene_selecting(scene, &[], Levels::All) else {
        return Vec::new();
    };
    let names = material_slot_names(scene);
    (0..)
        .zip(&mesh.materials)
        .filter_map(|(slot, material)| {
            let source = names.iter().position(|name| *name == material.name)?;
            lost_wrap(&mesh, slot, &textures[source])
        })
        .collect()
}

/// Imports FBX bytes with the textures their materials reference, embedded images included.
pub(crate) fn import_with_textures(bytes: &[u8], levels: Levels) -> Result<FbxImport, FbxImportError> {
    let scene = load(bytes, true, false)?;
    import_scene_selecting(&scene, &[], levels)
}

/// Loads and converts a scene (see the [module docs](self)); embedded images and animation only
/// when asked.
fn load(bytes: &[u8], embedded: bool, animation: bool) -> Result<ufbx::SceneRoot, FbxImportError> {
    let options = ufbx::LoadOpts {
        // External files (textures, geometry caches) aren't part of the mesh.
        ignore_animation: !animation,
        ignore_embedded: !embedded,
        load_external_files: false,
        target_axes: ufbx::CoordinateAxes {
            right: ufbx::CoordinateAxis::PositiveX,
            up: ufbx::CoordinateAxis::PositiveY,
            front: ufbx::CoordinateAxis::PositiveZ,
        },
        target_unit_meters: 1.0,
        space_conversion: ufbx::SpaceConversion::AdjustTransforms,
        handedness_conversion_axis: ufbx::MirrorAxis::Z,
        inherit_mode_handling: ufbx::InheritModeHandling::Compensate,
        use_blender_pbr_material: true,
        ..ufbx::LoadOpts::default()
    };
    ufbx::load_memory(bytes, options).map_err(|error| FbxImportError::Parse(format!("{error:?}")))
}

/// Imports a loaded scene.
fn import_scene(scene: &ufbx::Scene) -> Result<FbxImport, FbxImportError> {
    import_scene_with(scene, &[])
}

/// [`import_scene`], with the nodes in `extra_joints`, by ufbx's typed ID, among the skeleton's
/// joints whether a skin uses them or not.
fn import_scene_with(scene: &ufbx::Scene, extra_joints: &[u32]) -> Result<FbxImport, FbxImportError> {
    import_scene_selecting(scene, extra_joints, Levels::All)
}

/// [`import_scene_with`], reading the meshes `select` picks ([`levels::selected_meshes`]).
fn import_scene_selecting(
    scene: &ufbx::Scene,
    extra_joints: &[u32],
    select: Levels,
) -> Result<FbxImport, FbxImportError> {
    let nodes = flatten(scene);
    let meshes = levels::selected_meshes(&nodes, select)?;
    let skeleton = Skeleton::build_for(&nodes, &meshes, extra_joints)?;
    let mut builder = Builder {
        mesh: ImportedMesh { lods: vec![Lod::default()], ..ImportedMesh::default() },
        materials: HashMap::new(),
        slot_names: material_slot_names(scene),
        slots: Vec::new(),
        skeleton,
        targets: HashMap::new(),
        morph_channels: Vec::new(),
        mirror: scene.metadata.mirror_axis,
    };
    for visit in (0..nodes.len()).filter(|&visit| meshes[visit]) {
        builder.add_instance(&nodes, visit)?;
    }
    builder.finish()
}

/// The slot name of each of the scene's materials.
fn material_slot_names(scene: &ufbx::Scene) -> Vec<String> {
    let names: Vec<Option<&str>> = scene
        .materials
        .iter()
        .map(|material| Some(&*material.element.name).filter(|n| !n.is_empty()))
        .collect();
    slot_names(&names)
}

/// One node of the scene's depth-first walk.
struct SceneNode<'s> {
    node: &'s ufbx::Node,
    /// The visit of the parent node; `None` under the root.
    parent: Option<usize>,
}

/// The scene's nodes below the root, in depth-first order, children in file order.
fn flatten(scene: &ufbx::Scene) -> Vec<SceneNode<'_>> {
    let mut out = Vec::with_capacity(scene.nodes.len());
    let mut stack: Vec<(&ufbx::Node, Option<usize>)> =
        scene.root_node.children.iter().rev().map(|child| (&**child, None)).collect();
    while let Some((node, parent)) = stack.pop() {
        let visit = out.len();
        out.push(SceneNode { node, parent });
        stack.extend(node.children.iter().rev().map(|child| (&**child, Some(visit))));
    }
    out
}

/// The mesh's skeleton and palette while instances are added.
struct Skeleton {
    joints: Vec<Joint>,
    /// Model-space rest transform per joint.
    rest_world: Vec<DMat4>,
    /// Skeleton joint of each node (by ufbx's node ID) that is one.
    joint_of: HashMap<u32, u16>,
    binds: Vec<SkinBind>,
    /// Palette entry of each (joint, inverse bind matrix bits).
    bind_of: HashMap<(u16, [u32; 16]), u16>,
    /// Per vertex added so far.
    weights: Vec<SkinWeights>,
}

impl Skeleton {
    /// The skeleton of every skin a mesh instance uses and of `extra_joints` (by ufbx's typed ID,
    /// those in the scene), or `None` if no mesh is skinned and there are no extra joints.
    fn build(nodes: &[SceneNode<'_>], extra_joints: &[u32]) -> Result<Option<Self>, FbxImportError> {
        Self::build_for(nodes, &vec![true; nodes.len()], extra_joints)
    }

    /// [`Self::build`], over the mesh instances that are read (`meshes`, by visit) alone (M6 C14).
    fn build_for(
        nodes: &[SceneNode<'_>],
        meshes: &[bool],
        extra_joints: &[u32],
    ) -> Result<Option<Self>, FbxImportError> {
        let visit_of: HashMap<u32, usize> = nodes
            .iter()
            .enumerate()
            .map(|(visit, scene_node)| (scene_node.node.element.typed_id, visit))
            .collect();
        let mut included = vec![false; nodes.len()];
        let mut skinned = false;
        for scene_node in
            nodes.iter().zip(meshes).filter(|(_, read)| **read).map(|(scene_node, _)| scene_node)
        {
            let Some(mesh) = scene_node.node.mesh.as_deref() else { continue };
            let Some(skin) = skin_of(mesh) else { continue };
            for cluster in &skin.clusters {
                skinned = true;
                let bone = cluster.bone_node.as_deref().expect("ufbx lists only clusters with a bone");
                let visit = mapped_bone(&visit_of, bone, || name_of(&mesh.element))?;
                include_with_ancestors(&mut included, nodes, Some(visit));
            }
        }
        for node in extra_joints {
            if let Some(&visit) = visit_of.get(node) {
                skinned = true;
                include_with_ancestors(&mut included, nodes, Some(visit));
            }
        }
        if !skinned {
            return Ok(None);
        }
        let mut skeleton = Self {
            joints: Vec::new(),
            rest_world: Vec::new(),
            joint_of: HashMap::new(),
            binds: Vec::new(),
            bind_of: HashMap::new(),
            weights: Vec::new(),
        };
        for (visit, scene_node) in nodes.iter().enumerate() {
            if !included[visit] {
                continue;
            }
            let node = scene_node.node;
            let index = super::joint_index(skeleton.joints.len()).ok_or(FbxImportError::TooManyJoints)?;
            let parent =
                scene_node.parent.map(|parent| skeleton.joint_of[&nodes[parent].node.element.typed_id]);
            // Under the root, the node's local transform is its world one: the root is the identity
            // after conversion.
            skeleton.joints.push(Joint {
                name: name_of(&node.element),
                parent,
                rest: joint_transform(&curves::rest(node)),
            });
            skeleton.rest_world.push(dmat4(&curves::rest_world(node)));
            skeleton.joint_of.insert(node.element.typed_id, index);
        }
        Ok(Some(skeleton))
    }

    /// The palette entry for `joint` with `inverse_bind_matrix`, added if new.
    fn bind(&mut self, joint: u16, inverse_bind_matrix: DMat4) -> Result<u16, FbxImportError> {
        let matrix = inverse_bind_matrix.as_mat4().to_cols_array_2d();
        let bits: [u32; 16] = bytemuck::cast(matrix.map(|column| column.map(f32::to_bits)));
        if let Some(&bind) = self.bind_of.get(&(joint, bits)) {
            return Ok(bind);
        }
        let bind = u16::try_from(self.binds.len()).map_err(|_| FbxImportError::TooManyJoints)?;
        self.binds.push(SkinBind { joint, inverse_bind_matrix: matrix });
        self.bind_of.insert((joint, bits), bind);
        Ok(bind)
    }

    /// The palette entry that binds a static part at scene visit `visit` rigidly: to its
    /// nearest ancestor joint (or itself), else joint 0.
    fn rigid_bind(&mut self, nodes: &[SceneNode<'_>], visit: usize) -> Result<u16, FbxImportError> {
        let mut current = Some(visit);
        let joint = loop {
            match current {
                Some(at) => match self.joint_of.get(&nodes[at].node.element.typed_id) {
                    Some(&joint) => break joint,
                    None => current = nodes[at].parent,
                },
                None => break 0,
            }
        };
        let inverse = self.rest_world[usize::from(joint)].inverse();
        if !inverse.is_finite() {
            let node = self.joints[usize::from(joint)].name.clone();
            return Err(FbxImportError::DegenerateTransform { node });
        }
        self.bind(joint, inverse)
    }
}

// The implicit root is not a visit. A cluster must have both a visit and a joint.
fn mapped_bone<T: Copy>(
    map: &HashMap<u32, T>,
    bone: &ufbx::Node,
    mesh: impl FnOnce() -> String,
) -> Result<T, FbxImportError> {
    map.get(&bone.element.typed_id)
        .copied()
        .ok_or_else(|| FbxImportError::MissingBone { mesh: mesh(), bone: name_of(&bone.element) })
}

/// Marks `visit` and its ancestors, stopping at the first already marked.
fn include_with_ancestors(included: &mut [bool], nodes: &[SceneNode<'_>], mut visit: Option<usize>) {
    while let Some(current) = visit {
        if std::mem::replace(&mut included[current], true) {
            break;
        }
        visit = nodes[current].parent;
    }
}

/// The skin deformer of a mesh that is skinned (one with clusters).
fn skin_of(mesh: &ufbx::Mesh) -> Option<&ufbx::SkinDeformer> {
    mesh.skin_deformers.first().map(|skin| &**skin).filter(|skin| !skin.clusters.is_empty())
}

/// The sets of a mesh the anime data is read from, by name (see the [module docs](self)).
struct MeshSets<'m> {
    /// Texture coordinates: the first UV set not named [`OUTLINE_NORMAL_SET`].
    uv: Option<&'m ufbx::VertexVec2>,
    /// The data color: [`DATA_COLOR_SET`], else the first color set not named [`MATERIAL_ID_SET`].
    color: Option<&'m ufbx::VertexVec4>,
    material_ids: Option<&'m ufbx::VertexVec4>,
    outline: Option<&'m ufbx::VertexVec2>,
}

impl<'m> MeshSets<'m> {
    fn of(mesh: &'m ufbx::Mesh) -> Self {
        let uv_named = |name: &str| mesh.uv_sets.iter().find(|set| *set.name == *name);
        let color_named = |name: &str| mesh.color_sets.iter().find(|set| *set.name == *name);
        let color = color_named(DATA_COLOR_SET)
            .or_else(|| mesh.color_sets.iter().find(|set| *set.name != *MATERIAL_ID_SET));
        Self {
            uv: mesh.uv_sets.iter().find(|set| *set.name != *OUTLINE_NORMAL_SET).map(|set| &set.vertex_uv),
            color: color.map(|set| &set.vertex_color),
            material_ids: color_named(MATERIAL_ID_SET).map(|set| &set.vertex_color),
            outline: uv_named(OUTLINE_NORMAL_SET).map(|set| &set.vertex_uv),
        }
    }
}

/// The material ID a [`MATERIAL_ID_SET`] corner's red channel `value` holds, in sevenths.
fn material_id(value: f64, mesh: &str) -> Result<MaterialId, FbxImportError> {
    let sevenths = value * 7.0;
    let id = sevenths.round();
    let whole = sevenths.is_finite() && (sevenths - id).abs() <= MATERIAL_ID_TOLERANCE;
    whole
        .then(|| {
            (0.0..=f64::from(MATERIAL_IDS - 1)).contains(&id).then(|| MaterialId::new(id as u8)).flatten()
        })
        .flatten()
        .ok_or_else(|| FbxImportError::MaterialId { mesh: mesh.to_owned(), value })
}

/// The direction an octahedral encoding in -1 to 1 holds, of length 1 in the L1 norm: the inverse of
/// projecting a direction onto `|x| + |y| + |z| = 1` and folding the half below `z = 0` over the diagonals.
fn octahedral_direction([u, v]: [f64; 2]) -> DVec3 {
    let z = 1.0 - u.abs() - v.abs();
    if z >= 0.0 {
        DVec3::new(u, v, z)
    } else {
        let sign = |c: f64| if c >= 0.0 { 1.0 } else { -1.0 };
        DVec3::new((1.0 - v.abs()) * sign(u), (1.0 - u.abs()) * sign(v), z)
    }
}

/// The weight each of a blend channel's shapes takes at the channel's weight `weight`, by its keys'
/// weights `keys` (ascending, the full shape's last), as FBX evaluates a channel with in-between shapes
/// and ufbx's `effective_weight` is: the two keys around `weight` (an implicit key of no shape at 0
/// among them) share it linearly, and past the ends the nearest two extrapolate.
pub fn channel_split(keys: &[f64], weight: f64) -> Vec<f64> {
    let mut split = vec![0.0; keys.len()];
    // `None` is the implicit key at 0.
    let target = |key: Option<usize>| key.map_or(0.0, |k| keys[k]);
    let last_negative = keys.iter().rposition(|&key| key < 0.0);
    let (mut prev, mut next): (Option<usize>, Option<usize>) = (None, None);
    if weight > 0.0 {
        if let Some(k) = last_negative {
            prev = Some(k);
        }
        for (k, &key) in keys.iter().enumerate().skip(last_negative.map_or(0, |k| k + 1)) {
            prev = next;
            next = Some(k);
            if key > weight {
                break;
            }
        }
    } else {
        if last_negative.map_or(0, |k| k + 1) < keys.len() {
            prev = Some(last_negative.map_or(0, |k| k + 1));
        }
        for k in (0..=last_negative.map_or(-1, |k| k as isize)).rev() {
            prev = next;
            next = Some(k as usize);
            if keys[k as usize] < weight {
                break;
            }
        }
    }
    let delta = target(next) - target(prev);
    if delta != 0.0 {
        let t = (weight - target(prev)) / delta;
        if let Some(k) = prev {
            split[k] = 1.0 - t;
        }
        if let Some(k) = next {
            split[k] = t;
        }
    }
    split
}

/// A blend channel's morph targets: `(name, key)` for each, the key its shape's index among the
/// channel's keyframes, or `None` for a channel without keys, whose target is its
/// `target_shape` at its own weight. `unnamed` names an unnamed channel's full shape.
pub(crate) fn channel_targets(
    channel: &ufbx::BlendChannel,
    unnamed: impl FnOnce() -> String,
) -> Vec<(String, Option<usize>)> {
    let name = match &*channel.element.name {
        "" => unnamed(),
        name => name.to_owned(),
    };
    if channel.keyframes.is_empty() {
        return vec![(name, None)];
    }
    let last = channel.keyframes.len() - 1;
    channel
        .keyframes
        .iter()
        .enumerate()
        .map(|(k, keyframe)| {
            let shape = &*keyframe.shape.element.name;
            let target = if k == last {
                name.clone()
            } else if shape.is_empty() || shape == name {
                // To two decimals, trailing zeros trimmed: 33.3% is `@33.3`, not f64's `@33.300000000000004`.
                let percent = format!("{:.2}", keyframe.target_weight * 100.0);
                format!("{name}@{}", percent.trim_end_matches('0').trim_end_matches('.'))
            } else {
                shape.to_owned()
            };
            (target, Some(k))
        })
        .collect()
}

/// A channel's keys' weights, ascending, the full shape's last.
pub(crate) fn channel_keys(channel: &ufbx::BlendChannel) -> Vec<f64> {
    channel.keyframes.iter().map(|keyframe| keyframe.target_weight).collect()
}

struct Builder {
    mesh: ImportedMesh,
    /// FBX material (by ufbx's material ID; `None` for faces without one) → cooked material slot.
    materials: HashMap<Option<u32>, u32>,
    /// Slot names by ufbx's material ID.
    slot_names: Vec<String>,
    /// Per slot.
    slots: Vec<SlotTextures>,
    skeleton: Option<Skeleton>,
    /// Morph target name → index into `mesh.morph_targets`.
    targets: HashMap<String, usize>,
    morph_channels: Vec<(u32, Option<usize>)>,
    /// The axis ufbx mirrored the geometry in for handedness: its positions and normals, but not its UV
    /// sets, so an outline normal decoded from one is mirrored here.
    mirror: ufbx::MirrorAxis,
}

/// Face-corner data that one vertex holds: corners agreeing in all of it share a vertex.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct CornerKey {
    /// Index into the FBX mesh's vertices (positions).
    vertex: u32,
    /// The bits of the source normal (or the face's flat normal), texture coordinates and color.
    normal: [u32; 3],
    uv: [u32; 2],
    color: [u32; 4],
    /// The material ID, and the bits of the encoded outline normal if the mesh has one.
    material_id: u8,
    outline: Option<[u64; 2]>,
}

/// Where an added vertex came from, for its skin weights and morph deltas.
#[derive(Clone, Copy)]
struct VertexSource {
    /// Index into the FBX mesh's vertices.
    vertex: u32,
    /// The normal as the file stores it, `None` for a flat one.
    source_normal: Option<DVec3>,
    /// Transformed and normalized.
    normal: DVec3,
}

impl Builder {
    /// Adds the mesh of the node at scene visit `visit`, if it has one.
    fn add_instance(&mut self, nodes: &[SceneNode<'_>], visit: usize) -> Result<(), FbxImportError> {
        let node = nodes[visit].node;
        let Some(mesh) = node.mesh.as_deref() else { return Ok(()) };
        let mesh_name = name_of(&mesh.element);
        if mesh.skin_deformers.len() > 1 {
            return Err(FbxImportError::MultipleSkins { mesh: mesh_name, count: mesh.skin_deformers.len() });
        }
        let world = dmat4(&geometry_to_world(node));
        let linear = DMat3::from_mat4(world);
        if linear.determinant() == 0.0 {
            return Err(FbxImportError::DegenerateTransform { node: name_of(&node.element) });
        }
        let normal_matrix = linear.inverse().transpose();
        if !normal_matrix.is_finite() {
            return Err(FbxImportError::DegenerateTransform { node: name_of(&node.element) });
        }
        // A negative determinant mirrors the geometry, which turns counter-clockwise front
        // faces clockwise; swap two corners to restore the winding.
        let mirrored = world.determinant() < 0.0;
        let positions: Vec<DVec3> = mesh.vertices.iter().map(|&p| world.transform_point3(dvec3(p))).collect();
        let transform_normal = |n: DVec3| (normal_matrix * n).normalize_or(DVec3::Y);

        let sets = MeshSets::of(mesh);
        let base = u32::try_from(self.mesh.vertices.len()).map_err(|_| FbxImportError::TooLarge)?;
        let mut sources: Vec<VertexSource> = Vec::new();
        let mut triangle = vec![0u32; 3 * mesh.max_face_triangles];
        for part in &mesh.material_parts {
            if part.num_triangles == 0 {
                continue;
            }
            let index = part.index as usize;
            let material = node.materials.get(index).or_else(|| mesh.materials.get(index)).map(|m| &**m);
            let first_index = u32::try_from(self.mesh.indices.len()).map_err(|_| FbxImportError::TooLarge)?;
            // Corners already added in this part.
            let mut added: HashMap<CornerKey, u32> = HashMap::new();
            for &face in &part.face_indices {
                let face = mesh.faces[face as usize];
                if face.num_indices < 3 {
                    continue;
                }
                let count = ufbx::triangulate_face(&mut triangle, mesh, face) as usize;
                for &[a, b, c] in triangle[..3 * count].as_chunks::<3>().0 {
                    let corners = if mirrored { [a, c, b] } else { [a, b, c] };
                    // A triangle's corners share its ID: the renderer reads one corner's.
                    let id = match sets.material_ids {
                        Some(ids) => {
                            let mut found = [MaterialId::default(); 3];
                            for (k, &corner) in corners.iter().enumerate() {
                                found[k] = material_id(ids[corner as usize].x, &mesh_name)?;
                            }
                            if found[0] != found[1] || found[1] != found[2] {
                                let ids = found.map(MaterialId::get);
                                return Err(FbxImportError::MixedMaterialIds { mesh: mesh_name, ids });
                            }
                            found[0]
                        }
                        None => MaterialId::default(),
                    };
                    let flat = (!mesh.vertex_normal.exists).then(|| {
                        let [pa, pb, pc] =
                            corners.map(|corner| positions[mesh.vertex_indices[corner as usize] as usize]);
                        (pb - pa).cross(pc - pa).normalize_or(DVec3::Y)
                    });
                    for corner in corners {
                        let corner = corner as usize;
                        let vertex = mesh.vertex_indices[corner];
                        let source_normal =
                            mesh.vertex_normal.exists.then(|| dvec3(mesh.vertex_normal[corner]));
                        let uv = match sets.uv {
                            Some(uvs) => {
                                let uv = uvs[corner];
                                [uv.x as f32, (1.0 - uv.y) as f32]
                            }
                            None => [0.0; 2],
                        };
                        let color = sets.color.map(|colors| {
                            let c = colors[corner];
                            [c.x, c.y, c.z, c.w].map(|channel| channel as f32)
                        });
                        let outline = match sets.outline {
                            Some(outlines) => {
                                let encoded = outlines[corner];
                                let in_range = |c: f64| c.is_finite() && c.abs() <= 1.0 + 1e-6;
                                if !in_range(encoded.x) || !in_range(encoded.y) {
                                    let (u, v) = (encoded.x, encoded.y);
                                    return Err(FbxImportError::OutlineNormal { mesh: mesh_name, u, v });
                                }
                                Some([encoded.x, encoded.y])
                            }
                            None => None,
                        };
                        let key_normal = source_normal.or(flat).expect("one of them").as_vec3().to_array();
                        let key = CornerKey {
                            vertex,
                            normal: key_normal.map(f32::to_bits),
                            uv: uv.map(f32::to_bits),
                            color: color.unwrap_or([1.0; 4]).map(f32::to_bits),
                            material_id: id.get(),
                            outline: outline.map(|encoded| encoded.map(f64::to_bits)),
                        };
                        let index = match added.get(&key) {
                            Some(&index) => index,
                            None => {
                                let index = u32::try_from(self.mesh.vertices.len())
                                    .map_err(|_| FbxImportError::TooLarge)?;
                                let normal = source_normal
                                    .map_or_else(|| flat.expect("one of them"), transform_normal);
                                let normal32 = normal.as_vec3().to_array();
                                let outline_normal = outline.map_or(normal32, |encoded| {
                                    let mut direction = octahedral_direction(encoded);
                                    match self.mirror {
                                        ufbx::MirrorAxis::None => {}
                                        ufbx::MirrorAxis::X => direction.x = -direction.x,
                                        ufbx::MirrorAxis::Y => direction.y = -direction.y,
                                        ufbx::MirrorAxis::Z => direction.z = -direction.z,
                                    }
                                    transform_normal(direction).as_vec3().to_array()
                                });
                                self.mesh.vertices.push(Vertex {
                                    position: positions[vertex as usize].as_vec3().to_array(),
                                    normal: normal32,
                                    outline_normal,
                                    uv,
                                    color: color.map_or(VERTEX_COLOR_NEUTRAL, |[r, g, b, _]| {
                                        [unorm8(r), unorm8(g), unorm8(b)]
                                    }),
                                    flags: VertexFlags::with_material_id(id),
                                });
                                self.mesh.authored_outline.push(outline.is_some());
                                sources.push(VertexSource { vertex, source_normal, normal });
                                added.insert(key, index);
                                index
                            }
                        };
                        self.mesh.indices.push(index);
                    }
                }
            }
            let index_count = u32::try_from(self.mesh.indices.len()).map_err(|_| FbxImportError::TooLarge)?;
            if index_count == first_index {
                continue;
            }
            let material = self.material_slot(material)?;
            self.mesh.lods[0].submeshes.push(Submesh {
                first_index,
                index_count: index_count - first_index,
                material,
            });
        }

        if let Some(skeleton) = self.skeleton.as_mut() {
            let weights = match skin_of(mesh) {
                Some(skin) => {
                    let inverse_world = world.inverse();
                    if !inverse_world.is_finite() {
                        return Err(FbxImportError::DegenerateTransform { node: name_of(&node.element) });
                    }
                    let binds = skin
                        .clusters
                        .iter()
                        .map(|cluster| {
                            let bone =
                                cluster.bone_node.as_deref().expect("ufbx lists only clusters with a bone");
                            let joint = mapped_bone(&skeleton.joint_of, bone, || mesh_name.clone())?;
                            skeleton
                                .bind(joint, dmat4(&geometry_to_bone(mesh, node, cluster)) * inverse_world)
                        })
                        .collect::<Result<Vec<u16>, _>>()?;
                    sources.iter().map(|source| vertex_weights(skin, &binds, source.vertex)).collect()
                }
                None => vec![SkinWeights::rigid(skeleton.rigid_bind(nodes, visit)?); sources.len()],
            };
            skeleton.weights.extend(weights);
        }
        self.add_morph_targets(mesh, &mesh_name, linear, normal_matrix, &sources, base)
    }

    /// Adds the mesh's blend shape channels' deltas for its new vertices (`base..`, from
    /// `sources`), merging targets by name.
    fn add_morph_targets(
        &mut self,
        mesh: &ufbx::Mesh,
        mesh_name: &str,
        linear: DMat3,
        normal_matrix: DMat3,
        sources: &[VertexSource],
        base: u32,
    ) -> Result<(), FbxImportError> {
        // The merged targets this mesh has written to.
        let mut used = Vec::new();
        let channels = mesh.blend_deformers.iter().flat_map(|deformer| deformer.channels.iter());
        for (k, channel) in channels.enumerate() {
            let keys = channel_keys(channel);
            for (name, key) in channel_targets(channel, || format!("{mesh_name}/{k}")) {
                let (shape, default_weight) = match key {
                    None => match channel.target_shape.as_deref() {
                        Some(shape) => (shape, channel.weight as f32),
                        None => continue,
                    },
                    Some(key) => {
                        (&*channel.keyframes[key].shape, channel_split(&keys, channel.weight)[key] as f32)
                    }
                };
                let target = *self.targets.entry(name.clone()).or_insert_with(|| {
                    self.morph_channels.push((channel.element.typed_id, key));
                    self.mesh.morph_targets.push(ImportedMorphTarget {
                        name: name.clone(),
                        default_weight,
                        deltas: Vec::new(),
                    });
                    self.mesh.morph_targets.len() - 1
                });
                // Two of one mesh's targets under one name would move the same vertices twice.
                if used.contains(&target) {
                    return Err(FbxImportError::DuplicateMorphTarget { mesh: mesh_name.to_owned(), name });
                }
                used.push(target);
                self.add_shape(target, shape, mesh_name, &name, linear, normal_matrix, sources, base)?;
            }
        }
        Ok(())
    }

    /// Adds `shape`'s deltas for the mesh's new vertices (`base..`, from `sources`) to morph target
    /// `target`, named `name`.
    #[allow(clippy::too_many_arguments, reason = "the instance's transforms and vertices, passed through")]
    fn add_shape(
        &mut self,
        target: usize,
        shape: &ufbx::BlendShape,
        mesh_name: &str,
        name: &str,
        linear: DMat3,
        normal_matrix: DMat3,
        sources: &[VertexSource],
        base: u32,
    ) -> Result<(), FbxImportError> {
        // Offsets by mesh vertex: position and, if the file has them, normal.
        let mut offsets: HashMap<u32, (DVec3, Option<DVec3>)> = HashMap::with_capacity(shape.num_offsets);
        for (i, &vertex) in shape.offset_vertices.iter().enumerate() {
            let weight = shape.offset_weights.get(i).copied().unwrap_or(1.0);
            let position =
                shape.position_offsets.get(i).map_or(DVec3::ZERO, |&offset| dvec3(offset) * weight);
            let normal = shape.normal_offsets.get(i).map(|&offset| dvec3(offset) * weight);
            offsets.insert(vertex, (position, normal));
        }
        for (offset, source) in sources.iter().enumerate() {
            let Some(&(position, normal_offset)) = offsets.get(&source.vertex) else { continue };
            let position = (linear * position).as_vec3();
            let invalid = || FbxImportError::NonFiniteMorph {
                mesh: mesh_name.to_owned(),
                target: name.to_owned(),
                vertex: source.vertex,
            };
            if !position.is_finite() {
                return Err(invalid());
            }
            let normal = match (source.source_normal, normal_offset) {
                // The difference of the transformed, normalized full-weight and base normals:
                // exact at full weight once the shader renormalizes.
                (Some(source_normal), Some(normal_offset)) => {
                    let morphed = normal_matrix * (source_normal + normal_offset);
                    if !morphed.is_finite() {
                        return Err(invalid());
                    }
                    (morphed.normalize_or(source.normal) - source.normal).as_vec3()
                }
                _ => glam::Vec3::ZERO,
            };
            if position.abs().max_element() < MORPH_POSITION_EPSILON
                && normal.abs().max_element() < MORPH_NORMAL_EPSILON
            {
                continue;
            }
            self.mesh.morph_targets[target].deltas.push(ImportedDelta {
                vertex: base + offset as u32,
                position: position.to_array(),
                normal: normal.to_array(),
            });
        }
        Ok(())
    }

    fn material_slot(&mut self, material: Option<&ufbx::Material>) -> Result<u32, FbxImportError> {
        let id = material.map(|material| material.element.typed_id);
        if let Some(&slot) = self.materials.get(&id) {
            return Ok(slot);
        }
        let slot = u32::try_from(self.mesh.materials.len()).map_err(|_| FbxImportError::TooLarge)?;
        let name = id.map_or_else(|| DEFAULT_SLOT.to_owned(), |id| self.slot_names[id as usize].clone());
        let textures = material.map(slot_textures).unwrap_or_default();
        let generated = generated_material(material, textures.base_color.is_some())?;
        self.mesh.materials.push(ImportedMaterial { name, generated });
        self.slots.push(textures);
        self.materials.insert(id, slot);
        Ok(slot)
    }

    fn finish(mut self) -> Result<FbxImport, FbxImportError> {
        if self.mesh.indices.is_empty() {
            return Err(FbxImportError::NoGeometry);
        }
        self.mesh.lods[0].vertex_count =
            u32::try_from(self.mesh.vertices.len()).map_err(|_| FbxImportError::TooLarge)?;
        if let Some(skeleton) = self.skeleton {
            self.mesh.skin = Some(ImportedSkin {
                joints: skeleton.joints,
                binds: skeleton.binds,
                weights: skeleton.weights,
            });
        }
        Ok(FbxImport { mesh: self.mesh, slots: self.slots, morph_channels: self.morph_channels })
    }
}

/// Mesh vertex `vertex`'s influences through `binds` (each cluster's palette entry), reduced to
/// the four heaviest.
fn vertex_weights(skin: &ufbx::SkinDeformer, binds: &[u16], vertex: u32) -> SkinWeights {
    let influences = skin.vertices.get(vertex as usize).map_or(&[][..], |weights| {
        let start = weights.weight_begin as usize;
        skin.weights.get(start..start + weights.num_weights as usize).unwrap_or_default()
    });
    let strongest =
        SkinWeights::strongest(influences.iter().map(|w| (binds[w.cluster_index as usize], w.weight as f32)));
    // A skin has at least one cluster (`skin_of`), whose entry takes unweighted vertices.
    strongest.unwrap_or(SkinWeights::rigid(binds[0]))
}

/// The anime character material an FBX material describes (see the [module docs](self)); white
/// and opaque for faces without one, as glTF's default material is. `textured` says whether a texture is
/// connected to its color.
fn generated_material(
    material: Option<&ufbx::Material>,
    textured: bool,
) -> Result<AnimeCharacterMaterial, FbxImportError> {
    let Some(material) = material else {
        return Ok(AnimeCharacterMaterial {
            base_color: [1.0; 4],
            alpha: AlphaMode::Opaque,
            ..Default::default()
        });
    };
    let pbr = &material.pbr;
    let factor = if pbr.base_factor.has_value { pbr.base_factor.value_vec4.x } else { 1.0 };
    // What the color held before a texture was connected stays in the file (Blender writes its socket's
    // default gray) and isn't shown. Only 3ds Max's glTF material multiplies the two, as glTF does.
    let replaced = textured && material.shader_type != ufbx::ShaderType::GltfMaterial;
    let color = pbr.base_color.value_vec4;
    let [r, g, b] = if replaced { [1.0; 3] } else { [color.x, color.y, color.z] };
    let opacity = opacity(material).unwrap_or(1.0).clamp(0.0, 1.0);
    let base_color = [r * factor, g * factor, b * factor, opacity].map(|c| c as f32);
    let mut generated = AnimeCharacterMaterial {
        base_color,
        alpha: if opacity < 1.0 { AlphaMode::Blend } else { AlphaMode::Opaque },
        double_sided: material.features.double_sided.enabled,
        ..AnimeCharacterMaterial::default()
    };
    // What can't be read keeps its default; `check`'s `fbx-material-property` names it.
    apply_user_properties(&material.element, &mut generated);
    Ok(generated)
}

/// The opacity a material holds, if any. ufbx maps one for the shaders that have it as an input; FBX's own
/// Lambert and Phong hold it in `Opacity`, beside a transparency color and factor that programs disagree on.
/// A texture on the transparency takes the value's place, so the value says nothing then: Blender still writes
/// what its alpha held before. 3ds Max's glTF material multiplies the two, as with its color.
fn opacity(material: &ufbx::Material) -> Option<f64> {
    let (pbr, fbx) = (&material.pbr, &material.fbx);
    if pbr.opacity.has_value {
        let replaced =
            pbr.opacity.texture.is_some() && material.shader_type != ufbx::ShaderType::GltfMaterial;
        return (!replaced).then_some(pbr.opacity.value_vec4.x);
    }
    if fbx.transparency_color.texture.is_some() || fbx.transparency_factor.texture.is_some() {
        return None;
    }
    material.element.props.find_prop("Opacity").map(|prop| prop.value_vec4.x)
}

/// The `rim` extra's settings, which FBX user properties name `rim_<setting>` since they can't nest.
const RIM_SETTINGS: [&str; 6] = ["width", "strength", "threshold", "fresnel", "light_gate", "back_light"];

/// The material extras a user property may hold under its own name, in the order they're applied, as the glTF
/// importer applies them; then `rim_<setting>`, whose strength wins over `character_shading`'s.
const EXTRA_KEYS: [&str; 4] = ["shade_color", "outline_color", "character_shading", "rim_regions"];

/// A user property named as a material extra whose value can't be read as it (M6 C13): Blender's FBX export
/// writes a property group or an array of arrays as Python's text for it, not JSON. The importer leaves the
/// setting at its default, and `check`'s `fbx-material-property` names it.
#[derive(Clone, Debug, PartialEq)]
pub struct UnreadableProperty {
    /// The property's name.
    pub name: String,
    /// What it holds, as text: a string's first 60 characters, or the property's type.
    pub value: String,
}

/// Applies an element's user properties named as material extras (see the [module docs](self)) to
/// `generated`, through the glTF importer's own reader, and returns those it couldn't read, which keep their
/// defaults. Every other user property is left unread, as glTF's unknown extras are, so no property fails an
/// import.
pub fn apply_user_properties(
    element: &ufbx::Element,
    generated: &mut AnimeCharacterMaterial,
) -> Vec<UnreadableProperty> {
    use serde_json::{Map, Value};
    let number = |x: f64| serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number);
    let numbers = |values: &[f64]| Value::Array(values.iter().map(|&x| number(x)).collect());
    // (where it's applied, its name, its extras as glTF holds them or `None` if they can't be, what it holds).
    let mut found: Vec<(usize, String, Option<Value>, String)> = Vec::new();
    for prop in element.props.props.iter().filter(|prop| prop.flags.has_any(ufbx::PropFlags::USER_DEFINED)) {
        let name = &*prop.name;
        let (order, wrap): (usize, Box<dyn Fn(Value) -> Value>) =
            if let Some(order) = EXTRA_KEYS.iter().position(|key| *key == name) {
                (order, Box::new(move |value| Value::Object(Map::from_iter([(name.to_owned(), value)]))))
            } else if let Some(setting) =
                name.strip_prefix("rim_").filter(|setting| RIM_SETTINGS.contains(setting))
            {
                let rim = move |value| Value::Object(Map::from_iter([(setting.to_owned(), value)]));
                (
                    EXTRA_KEYS.len(),
                    Box::new(move |value| Value::Object(Map::from_iter([("rim".to_owned(), rim(value))]))),
                )
            } else if name == "rim" {
                // A group, which FBX can't hold: Blender writes its text.
                (EXTRA_KEYS.len(), Box::new(|_| Value::Null))
            } else {
                continue;
            };
        let v = prop.value_vec4;
        let value = match prop.type_ {
            _ if name == "rim" => None,
            ufbx::PropType::Integer => Some(Value::from(prop.value_int)),
            ufbx::PropType::Number | ufbx::PropType::Distance => Some(number(v.x)),
            ufbx::PropType::Vector
            | ufbx::PropType::Color
            | ufbx::PropType::Translation
            | ufbx::PropType::Rotation
            | ufbx::PropType::Scaling => Some(numbers(&[v.x, v.y, v.z])),
            ufbx::PropType::ColorWithAlpha => Some(numbers(&[v.x, v.y, v.z, v.w])),
            ufbx::PropType::String => {
                serde_json::from_str::<Value>(&prop.value_str).ok().filter(Value::is_array)
            }
            _ => None,
        };
        let held = if prop.type_ == ufbx::PropType::String {
            let text: String = prop.value_str.chars().take(60).collect();
            format!("{text:?}")
        } else {
            format!("{:?}", prop.type_)
        };
        found.push((order, name.to_owned(), value.map(wrap), held));
    }
    found.sort_by_key(|(order, ..)| *order);
    let mut unreadable = Vec::new();
    for (_, name, extras, value) in found {
        // The reader reads before it sets anything, so one that fails leaves the material as it was.
        let read = extras
            .is_some_and(|extras| crate::import::gltf::apply_material_extras(generated, extras).is_ok());
        if !read {
            unreadable.push(UnreadableProperty { name, value });
        }
    }
    unreadable
}

/// The textures `material` references for the uses the anime character family has.
fn slot_textures(material: &ufbx::Material) -> SlotTextures {
    let texture = |map: &ufbx::MaterialMap| map.texture.as_deref().and_then(fbx_texture);
    let pbr = &material.pbr;
    SlotTextures {
        base_color: texture(&pbr.base_color).or_else(|| texture(&material.fbx.diffuse_color)),
        normal: texture(&pbr.normal_map).or_else(|| texture(&material.fbx.normal_map)),
    }
}

/// How the textures of [`slot_textures`] go on past their edges.
fn wrapped(material: &ufbx::Material) -> Vec<WrappedTexture> {
    let (pbr, own) = (&material.pbr, &material.fbx);
    let mode = |mode: ufbx::WrapMode| match mode {
        ufbx::WrapMode::Repeat => WrappingMode::Repeat,
        ufbx::WrapMode::Clamp => WrappingMode::ClampToEdge,
    };
    let texture = |map: &ufbx::MaterialMap| {
        let texture = map.texture.as_deref()?;
        let file = file_of(texture)?;
        Some((fbx_texture(texture)?.name, [mode(file.wrap_u), mode(file.wrap_v)]))
    };
    [
        texture(&pbr.base_color).or_else(|| texture(&own.diffuse_color)),
        texture(&pbr.normal_map).or_else(|| texture(&own.normal_map)),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The texture that holds an image: a file texture itself, the first file of a layered or procedural one.
fn file_of(texture: &ufbx::Texture) -> Option<&ufbx::Texture> {
    match texture.type_ {
        ufbx::TextureType::File => Some(texture),
        _ => texture.file_textures.first().map(|file| &**file),
    }
}

/// A texture's image ([`file_of`]).
fn fbx_texture(texture: &ufbx::Texture) -> Option<FbxTexture> {
    let file = file_of(texture)?;
    let relative = match &*file.relative_filename {
        "" => &*file.filename,
        relative => relative,
    };
    let relative = relative.replace('\\', "/");
    // The file's stem says more than the texture's name, which exporters make up
    // (Blender's are `base_color_texture` and the like).
    let name = match Path::new(&relative).file_stem().and_then(|stem| stem.to_str()) {
        Some(stem) if !stem.is_empty() => stem.to_owned(),
        _ => file.element.name.to_string(),
    };
    let embedded = (!file.content.is_empty()).then(|| file.content.to_vec());
    (!relative.is_empty() || embedded.is_some()).then_some(FbxTexture { name, file: relative, embedded })
}

/// An element's name, or `#<id>` (ufbx's ID within its type) when it has none.
fn name_of(element: &ufbx::Element) -> String {
    match &*element.name {
        "" => format!("#{}", element.typed_id),
        name => name.to_owned(),
    }
}

fn dvec3(v: ufbx::Vec3) -> DVec3 {
    DVec3::new(v.x, v.y, v.z)
}

/// `node`'s geometry in model space at rest, as ufbx's `geometry_to_world`, in Rust (M6 A2): its
/// world rest, then its geometric transform.
fn geometry_to_world(node: &ufbx::Node) -> ufbx::Matrix {
    let world = curves::rest_world(node);
    curves::geometry_to_node(node).map_or(world, |geometry| curves::matrix_mul(&world, &geometry))
}

/// A cluster's mesh-to-bone matrix with the mesh's geometric transform on it, as ufbx's
/// `geometry_to_bone`, the geometric transform in Rust (M6 A2). The mesh-to-bone matrix is the
/// file's own (its `Transform`), mirrored and scaled by the conversion, which is exact; ufbx takes
/// the geometric transform of the mesh's first instance, as here.
fn geometry_to_bone(mesh: &ufbx::Mesh, node: &ufbx::Node, cluster: &ufbx::SkinCluster) -> ufbx::Matrix {
    let owner = mesh.element.instances.first().map_or(node, |instance| &**instance);
    curves::geometry_to_node(owner).map_or(cluster.mesh_node_to_bone, |geometry| {
        curves::matrix_mul(&cluster.mesh_node_to_bone, &geometry)
    })
}

/// ufbx's affine 3 × 4 matrix, column by column.
fn dmat4(m: &ufbx::Matrix) -> DMat4 {
    DMat4::from_cols(
        DVec4::new(m.m00, m.m10, m.m20, 0.0),
        DVec4::new(m.m01, m.m11, m.m21, 0.0),
        DVec4::new(m.m02, m.m12, m.m22, 0.0),
        DVec4::new(m.m03, m.m13, m.m23, 1.0),
    )
}

fn joint_transform(transform: &ufbx::Transform) -> JointTransform {
    let ufbx::Transform { translation: t, rotation: r, scale: s } = *transform;
    JointTransform {
        translation: dvec3(t).as_vec3().to_array(),
        rotation: DQuat::from_xyzw(r.x, r.y, r.z, r.w).normalize().as_quat().to_array(),
        scale: dvec3(s).as_vec3().to_array(),
    }
}

impl fmt::Display for FbxTexture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (&self.embedded, self.file.as_str()) {
            (Some(_), "") => write!(f, "{} (embedded)", self.name),
            (Some(_), file) => write!(f, "{file} (embedded)"),
            (None, file) => f.write_str(file),
        }
    }
}
