//! An FBX's authored levels (M6 C14, [`crate::authored_levels`]): a node's level is its place among a level
//! group's children (Maya's and 3ds Max's LOD groups, ufbx's `LodGroup` attribute), else its name's `_LOD<n>`
//! ([`level_suffix`]), else its parent's, else 0. A child of a group named for another level is an error, and so
//! is a group inside a group.

use super::{FbxImportError, SceneNode, flatten, import_scene_selecting, load, name_of};
use crate::import::{Levels, level_near_miss, level_suffix};
use crate::mesh::ImportedMesh;

/// One authored level of FBX bytes: the mesh of the nodes at `level` alone, on the skeleton their skins make.
pub fn import_level(bytes: &[u8], level: u32) -> Result<ImportedMesh, FbxImportError> {
    let scene = load(bytes, false, false)?;
    import_scene_selecting(&scene, &[], Levels::Only(level)).map(|import| import.mesh)
}

/// The authored levels of the scene's nodes with a mesh, as [`import_level`] reads them, increasing: `[0]` for a
/// scene with neither a level group nor a node named `_LOD<n>`.
pub fn mesh_levels(bytes: &[u8]) -> Result<Vec<u32>, FbxImportError> {
    let scene = load(bytes, false, false)?;
    let nodes = flatten(&scene);
    let levels = node_levels(&nodes)?;
    let mut found: Vec<u32> = (nodes.iter().zip(levels))
        .filter(|(visit, _)| visit.node.mesh.is_some())
        .map(|(_, level)| level)
        .collect();
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

/// The scene's node names that look like a level's but aren't ([`level_near_miss`]), in scene order.
pub fn level_near_misses(bytes: &[u8]) -> Result<Vec<String>, FbxImportError> {
    let scene = load(bytes, false, false)?;
    let nodes = flatten(&scene);
    Ok(nodes.iter().map(|visit| name_of(&visit.node.element)).filter(|name| level_near_miss(name)).collect())
}

/// Whether each visit's mesh is read under `select`: every one, or those at its level ([`node_levels`]).
pub(super) fn selected_meshes(nodes: &[SceneNode<'_>], select: Levels) -> Result<Vec<bool>, FbxImportError> {
    Ok(match select {
        Levels::All => vec![true; nodes.len()],
        Levels::Only(level) => node_levels(nodes)?.into_iter().map(|at| at == level).collect(),
    })
}

/// Each visit's level, as the [module docs](self) say.
fn node_levels(nodes: &[SceneNode<'_>]) -> Result<Vec<u32>, FbxImportError> {
    let mut levels: Vec<u32> = Vec::with_capacity(nodes.len());
    for visit in nodes {
        let node = visit.node;
        if node.attrib_type == ufbx::ElementType::LodGroup {
            let mut above = visit.parent;
            while let Some(at) = above {
                if nodes[at].node.attrib_type == ufbx::ElementType::LodGroup {
                    let (group, outer) = (name_of(&node.element), name_of(&nodes[at].node.element));
                    return Err(FbxImportError::NestedLevelGroup { group, outer });
                }
                above = nodes[at].parent;
            }
        }
        let named = level_suffix(&name_of(&node.element));
        let parent = visit.parent.map(|parent| nodes[parent].node);
        let group = parent.filter(|parent| parent.attrib_type == ufbx::ElementType::LodGroup).map(|parent| {
            let place =
                parent.children.iter().position(|child| child.element.typed_id == node.element.typed_id);
            place.expect("a node is among its parent's children") as u32
        });
        let level = match (group, named) {
            (Some(group), Some(named)) if group != named => {
                return Err(FbxImportError::LevelConflict { node: name_of(&node.element), group, named });
            }
            (Some(level), _) | (None, Some(level)) => level,
            (None, None) => visit.parent.map_or(0, |parent| levels[parent]),
        };
        levels.push(level);
    }
    Ok(levels)
}
