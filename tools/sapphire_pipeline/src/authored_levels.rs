//! Authored levels (M6 C14): a mesh whose LODs were modelled by hand, cooked as they were modelled, in place of
//! the simplifier's chain ([`crate::optimize`]).
//!
//! A mesh's sidecar asks with `lods: (authored: true)` ([`LodSettings::authored`]); without it nothing here runs,
//! and every source imports, simplifies and cooks as it always has.
//!
//! - **Which nodes are which level.** In a glTF, a node named `<mesh>_LOD<n>` and everything under it is level
//!   `n` ([`level_suffix`]); in an FBX too, and a level group's children (Maya's and 3ds Max's LOD groups) are
//!   levels 0, 1, 2… in order. Every other mesh node is LOD0 (`_LOD0` may name it). The levels count up from 1
//!   with none left out.
//! - **Each level is held to LOD0** ([`check`]): the same skeleton (each of its joints one of LOD0's, by unique name,
//!   with the same parent and rest, and each bind one of LOD0's, the same joint in the same pose), material
//!   slots LOD0 has (a level may leave a slot out, as when a part is dropped from far levels, but may not add
//!   one, nor use one a level before it left out), the same morph targets by name, resting at the same weights,
//!   and, slot by slot, the data sets LOD0's vertices carry (data colours, authored outline normals; region IDs
//!   under a folded material are the cook audit's, [`crate::audit`]). A mismatch is an import error
//!   ([`LevelError`]) naming the level, what differs and the fix.
//! - **Joined into one mesh** ([`join`]): LOD0's vertices and triangles first, then each level's, its slots, binds
//!   and targets renumbered as LOD0's, and its triangles as that level of [`ImportedMesh::lods`]. The rest of the
//!   cook takes levels a mesh comes with as they are ([`crate::optimize`]'s baked chain, as for a tree's foliage
//!   bake): merged by material, reordered for the vertex cache, never simplified or dropped. Each level's
//!   outline normals are baked over its own triangles ([`crate::bake::outline_normals`]).
//! - **Switch distances come from the existing rule.** A level's [`Lod::error`] is its measured distance from
//!   LOD0 ([`deviation`]: the farthest any vertex of either lies from the other's surface, in the rest pose, in
//!   meters), chained over the steps as the simplifier's is ([`join`]), and a level with the shape of the one
//!   before is refused. The measure is geometric alone: normals, UVs, colours and region IDs don't count. The
//!   renderer projects it to pixels as it does the
//!   simplifier's estimate, so an authored level switches by the same screen-size rule as a simplified one, at
//!   the distance its own shape earns. The mobile cook drops the first `mobile_skip` levels (1 unless the
//!   sidecar says), as it does the simplifier's.
//!
//! Authored meshes cook under their format's importer stage (`gltf::IMPORTER`, `fbx::IMPORTER`) and their sidecar's
//! `authored`, which keys them apart from every other mesh: a change to what this module makes bumps both stages.
//!
//! A level's vertices are its own, unlike a simplified level's, which index LOD0's: the prefix layout puts the
//! coarser levels' vertices first, so a LOD0 draw stores and skins every level's (about 75% more than LOD0 alone
//! for three levels, each half the one before).
//!
//! What isn't here: a source that cooks clips (its clips address LOD0's morph targets, so the animations go in
//! their own file, on this mesh's skeleton), VRM and assemblies, foliage with a bake's levels, and zones, whose
//! levels are always simplified.

use std::collections::HashMap;
use std::fmt;

use glam::{Affine3, Mat4, Vec3};
use sapphire_assets::mesh::{Lod, Submesh, VERTEX_COLOR_NEUTRAL};
use sapphire_assets::skeleton::Joint;

#[cfg(doc)]
use crate::import::level_suffix;
use crate::mesh::{ImportedDelta, ImportedMesh};
#[cfg(doc)]
use crate::optimize::LodSettings;

/// Why a source's authored levels can't cook. Each names the fix.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum LevelError {
    #[error(
        "the sidecar asks for authored LODs (`lods: (authored: true)`), but no mesh node is named `<mesh>_LOD<n>` or \
         sits in a level group: name each level's nodes so, or take `authored` out of `lods` to let the simplifier \
         make the levels"
    )]
    NoLevels,
    #[error(
        "level {missing} is missing, while the source has levels {found:?}: levels count up from 1 with none left \
         out, so rename the nodes of the levels after it one down"
    )]
    Gap { missing: u32, found: Vec<u32> },
    #[error(
        "level {level} is {}, and LOD0 is {}: bind every level to LOD0's armature, or none",
        skinned(*level_skinned),
        skinned(!*level_skinned)
    )]
    Skinned { level: u32, level_skinned: bool },
    #[error("level {level}'s joint `{joint}` {what}: bind every level to LOD0's armature, unchanged")]
    Joint { level: u32, joint: String, what: JointDifference },
    #[error(
        "level {level}'s joint name `{joint}` is ambiguous: give each joint a unique name across the armature"
    )]
    AmbiguousJoint { level: u32, joint: String },
    #[error(
        "level {level} binds joint `{joint}` in another pose than LOD0 does (its inverse bind matrix differs): bind \
         level {level} to the armature in the pose LOD0 was bound in"
    )]
    BindPose { level: u32, joint: String },
    #[error(
        "level {level} uses material slot `{slot}`, which LOD0 doesn't (LOD0's: {}): give level {level}'s faces one \
         of LOD0's materials",
        lod0.join(", ")
    )]
    Slot { level: u32, slot: String, lod0: Vec<String> },
    #[error(
        "level {level}'s morph targets aren't LOD0's ({}): export the same shape keys, by the same names, on every \
         level",
        morph_difference(missing, extra)
    )]
    Morphs { level: u32, missing: Vec<String>, extra: Vec<String> },
    #[error(
        "level {level}'s morph target `{target}` rests at weight {level_weight}, and LOD0's at {lod0_weight}: rest \
         it at LOD0's weight on every level"
    )]
    MorphRest { level: u32, target: String, level_weight: f32, lod0_weight: f32 },
    #[error(
        "no mesh node is at LOD0, while the source has levels {found:?}: leave the full-detail mesh's name \
         unsuffixed or name it `_LOD0` (a lone far level kept on its own cooks without `authored`)"
    )]
    NoLod0 { found: Vec<u32> },
    #[error(
        "level {level} uses material slot `{slot}`, which level {before} left out: a slot a level leaves out stays \
         out at every later level (the renderer draws a level's slots from the levels before it), so leave `{slot}` \
         out of level {level} too, or keep it in level {before}"
    )]
    SlotReturns { level: u32, slot: String, before: u32 },
    #[error(
        "level {level} has level {before}'s shape exactly, so it would draw in level {before}'s place at every \
         distance: take it out, or change its shape (a level switches by how far its surface lies from the one \
         before)"
    )]
    SameShape { level: u32, before: u32 },
    #[error(
        "level {level}'s rest position is nonfinite: check its morphs, joint transforms and inverse binds"
    )]
    NonFiniteRest { level: u32 },
    #[error(
        "level {level}'s slot `{slot}` has no {set}, and LOD0's has: the outline would change where the level \
         switches, so export {set} on every level"
    )]
    DataSet { level: u32, slot: String, set: &'static str },
}

/// The data colour set, as [`LevelError::DataSet`] names it.
const DATA_COLOUR: &str = "data colours (a glTF's `COLOR_0`, an FBX's `sapphire_data` colour set)";
/// The outline normal set, as [`LevelError::DataSet`] names it.
const OUTLINE_NORMALS: &str = "authored outline normals (`_OUTLINE_NORMAL`)";

/// How a level's joint differs from LOD0's ([`LevelError::Joint`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JointDifference {
    /// LOD0's skeleton has no joint of that name.
    NotInLod0,
    /// Its parent is another joint than LOD0's (`None`: a root).
    Parent { level: Option<String>, lod0: Option<String> },
    /// It rests elsewhere relative to its parent.
    Rest,
}

impl fmt::Display for JointDifference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = |joint: &Option<String>| {
            joint.as_ref().map_or_else(|| "none (a root)".to_owned(), |j| format!("`{j}`"))
        };
        match self {
            Self::NotInLod0 => f.write_str("isn't in LOD0's skeleton"),
            Self::Parent { level, lod0 } => {
                write!(f, "has parent {}, where LOD0's has {}", name(level), name(lod0))
            }
            Self::Rest => f.write_str("rests elsewhere than LOD0's"),
        }
    }
}

fn skinned(skinned: bool) -> &'static str {
    if skinned { "skinned" } else { "not skinned" }
}

fn morph_difference(missing: &[String], extra: &[String]) -> String {
    let list = |names: &[String]| names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
    match (missing.is_empty(), extra.is_empty()) {
        (false, true) => format!("it lacks {}", list(missing)),
        (true, false) => format!("it adds {}", list(extra)),
        _ => format!("it lacks {} and adds {}", list(missing), list(extra)),
    }
}

/// How many levels after LOD0 a source has, from the levels its mesh nodes stand at (increasing, as the importers'
/// `mesh_levels` give them): at least one, counting up from 1 with none left out.
pub fn level_count(found: &[u32]) -> Result<u32, LevelError> {
    let levels: Vec<u32> = found.iter().copied().filter(|&level| level > 0).collect();
    if levels.is_empty() {
        return Err(LevelError::NoLevels);
    }
    if found.first() != Some(&0) {
        return Err(LevelError::NoLod0 { found: levels });
    }
    match (1..).zip(&levels).find(|&(expected, &level)| level != expected) {
        Some((missing, _)) => Err(LevelError::Gap { missing, found: levels }),
        None => Ok(levels.len() as u32),
    }
}

/// Holds `level`, level `index` of a source, to `lod0`, as the [module docs](self) say.
pub fn check(lod0: &ImportedMesh, level: &ImportedMesh, index: u32) -> Result<(), LevelError> {
    checked_binds(lod0, level, index).map(|_| ())
}

/// Check compatibility once, keeping the resulting palette mapping for the join.
fn checked_binds(lod0: &ImportedMesh, level: &ImportedMesh, index: u32) -> Result<Vec<u16>, LevelError> {
    let binds = check_skin(lod0, level, index)?;
    let slots: Vec<String> = lod0.materials.iter().map(|slot| slot.name.clone()).collect();
    if let Some(slot) = level.materials.iter().find(|slot| !slots.contains(&slot.name)) {
        return Err(LevelError::Slot { level: index, slot: slot.name.clone(), lod0: slots });
    }
    let names = |mesh: &ImportedMesh| -> Vec<String> {
        let mut names: Vec<String> = mesh.morph_targets.iter().map(|target| target.name.clone()).collect();
        names.sort_unstable();
        names
    };
    let (ours, theirs) = (names(lod0), names(level));
    if ours != theirs {
        return Err(LevelError::Morphs {
            level: index,
            missing: ours.iter().filter(|name| !theirs.contains(name)).cloned().collect(),
            extra: theirs.iter().filter(|name| !ours.contains(name)).cloned().collect(),
        });
    }
    check_data_sets(lod0, level, index)?;
    for target in &level.morph_targets {
        let rest = lod0.morph_targets.iter().find(|ours| ours.name == target.name).expect("the same names");
        if rest.default_weight != target.default_weight {
            return Err(LevelError::MorphRest {
                level: index,
                target: target.name.clone(),
                level_weight: target.default_weight,
                lod0_weight: rest.default_weight,
            });
        }
    }
    Ok(binds)
}

/// [`check`]'s data sets, slot by slot: where LOD0's vertices of a slot carry data colours or authored outline
/// normals, the level's of that slot must too. An exporter that drops a set leaves the level neutral colours or
/// none authored, which is all an import can tell of a set that isn't there.
fn check_data_sets(lod0: &ImportedMesh, level: &ImportedMesh, index: u32) -> Result<(), LevelError> {
    for (slot, name) in level.materials.iter().enumerate() {
        let Some(own) = lod0.materials.iter().position(|ours| ours.name == name.name) else { continue };
        let (ours, theirs) = (slot_vertices(lod0, own), slot_vertices(level, slot));
        let painted = |mesh: &ImportedMesh, vertices: &[usize]| {
            vertices.iter().any(|&v| mesh.vertices[v].color != VERTEX_COLOR_NEUTRAL)
        };
        let outlined = |mesh: &ImportedMesh, vertices: &[usize]| {
            vertices.iter().any(|&v| mesh.authored_outline.get(v) == Some(&true))
        };
        let missing = |set| Err(LevelError::DataSet { level: index, slot: name.name.clone(), set });
        if painted(lod0, &ours) && !painted(level, &theirs) {
            return missing(DATA_COLOUR);
        }
        if outlined(lod0, &ours) && !outlined(level, &theirs) {
            return missing(OUTLINE_NORMALS);
        }
    }
    Ok(())
}

/// The vertices of a one-level mesh's triangles in slot `slot`, each once.
fn slot_vertices(mesh: &ImportedMesh, slot: usize) -> Vec<usize> {
    let mut vertices: Vec<usize> = (mesh.lods[0].submeshes.iter())
        .filter(|submesh| submesh.material as usize == slot)
        .flat_map(|submesh| {
            &mesh.indices[submesh.first_index as usize..(submesh.first_index + submesh.index_count) as usize]
        })
        .map(|&index| index as usize)
        .collect();
    vertices.sort_unstable();
    vertices.dedup();
    vertices
}

/// The slot names a one-level mesh's triangles use.
fn used_slots(mesh: &ImportedMesh) -> Vec<String> {
    (mesh.lods[0].submeshes.iter())
        .filter(|submesh| submesh.index_count > 0)
        .map(|submesh| mesh.materials[submesh.material as usize].name.clone())
        .collect()
}

/// [`check`]'s skeleton: skinned alike, each of the level's joints one of LOD0's by name, under the same parent
/// and resting the same, and each of its binds one of LOD0's.
fn check_skin(lod0: &ImportedMesh, level: &ImportedMesh, index: u32) -> Result<Vec<u16>, LevelError> {
    let (ours, theirs) = match (&lod0.skin, &level.skin) {
        (None, None) => return Ok(Vec::new()),
        (Some(ours), Some(theirs)) => (ours, theirs),
        (_, theirs) => return Err(LevelError::Skinned { level: index, level_skinned: theirs.is_some() }),
    };
    fn by_name(joints: &[Joint], level: u32) -> Result<HashMap<&str, &Joint>, LevelError> {
        let mut names = HashMap::new();
        for joint in joints {
            if names.insert(joint.name.as_str(), joint).is_some() {
                return Err(LevelError::AmbiguousJoint { level, joint: joint.name.clone() });
            }
        }
        Ok(names)
    }
    by_name(&theirs.joints, index)?;
    let names = by_name(&ours.joints, 0)?;
    let parent_name =
        |joints: &[Joint], parent: Option<u16>| parent.map(|parent| joints[usize::from(parent)].name.clone());
    for joint in &theirs.joints {
        let fail = |what| LevelError::Joint { level: index, joint: joint.name.clone(), what };
        let Some(own) = names.get(joint.name.as_str()) else {
            return Err(fail(JointDifference::NotInLod0));
        };
        let (level_parent, lod0_parent) =
            (parent_name(&theirs.joints, joint.parent), parent_name(&ours.joints, own.parent));
        if level_parent != lod0_parent {
            return Err(fail(JointDifference::Parent { level: level_parent, lod0: lod0_parent }));
        }
        if own.rest != joint.rest {
            return Err(fail(JointDifference::Rest));
        }
    }
    bind_remap(lod0, level, index)
}

/// Exact finite inverse bind components, with both signs of zero naming the same pose.
fn matrix_bits(matrix: &[[f32; 4]; 4]) -> [u32; 16] {
    bytemuck::cast(matrix.map(|column| column.map(|value| if value == 0.0 { 0 } else { value.to_bits() })))
}

/// LOD0's palette entry for each of `level`'s: the same joint, by name, with the same inverse bind matrix.
fn bind_remap(lod0: &ImportedMesh, level: &ImportedMesh, index: u32) -> Result<Vec<u16>, LevelError> {
    let (Some(ours), Some(theirs)) = (&lod0.skin, &level.skin) else { return Ok(Vec::new()) };
    let entry: HashMap<(&str, [u32; 16]), u16> = (0..)
        .zip(&ours.binds)
        .map(|(entry, bind)| {
            (
                (ours.joints[usize::from(bind.joint)].name.as_str(), matrix_bits(&bind.inverse_bind_matrix)),
                entry,
            )
        })
        .collect();
    theirs
        .binds
        .iter()
        .map(|bind| {
            let joint = &theirs.joints[usize::from(bind.joint)].name;
            entry
                .get(&(joint.as_str(), matrix_bits(&bind.inverse_bind_matrix)))
                .copied()
                .ok_or_else(|| LevelError::BindPose { level: index, joint: joint.clone() })
        })
        .collect()
}

/// Evaluate the surface the renderer sees at rest just for error measurement. Packing still needs the
/// original bind-space positions and the full morph deltas.
fn rest_positions(mesh: &ImportedMesh, level: u32) -> Result<Vec<Vec3>, LevelError> {
    let mut positions: Vec<_> = mesh.vertices.iter().map(|v| Vec3::from(v.position)).collect();
    for target in &mesh.morph_targets {
        if target.default_weight != 0.0 {
            for delta in &target.deltas {
                positions[delta.vertex as usize] += Vec3::from(delta.position) * target.default_weight;
            }
        }
    }
    if let Some(skin) = &mesh.skin {
        let model = crate::clip::rest_model(&sapphire_assets::skeleton::Skeleton::new(&skin.joints));
        let palette: Vec<_> = skin
            .binds
            .iter()
            .map(|bind| {
                let inverse = Affine3::from_mat4(Mat4::from_cols_array_2d(&bind.inverse_bind_matrix));
                model[usize::from(bind.joint)] * inverse
            })
            .collect();
        for (position, weights) in positions.iter_mut().zip(&skin.weights) {
            let mut rest = Vec3::ZERO;
            for (&bind, &weight) in weights.binds.iter().zip(&weights.weights) {
                if weight > 0.0 {
                    rest += palette[usize::from(bind)].transform_point3(*position) * weight;
                }
            }
            *position = rest;
        }
    }
    if positions.iter().any(|p| !p.is_finite()) {
        return Err(LevelError::NonFiniteRest { level });
    }
    Ok(positions)
}

/// `lod0` with `levels` (levels 1, 2… in order) after it, each [`check`]ed and renumbered into LOD0's slots,
/// palette and targets, its triangles a level of [`ImportedMesh::lods`], as the [module docs](self) say. A level
/// uses no slot the level before left out ([`LevelError::SlotReturns`]), and its shape differs from the level
/// before's ([`LevelError::SameShape`]). Its error chains the steps, as the simplifier's does:
/// `error_k = max(deviation(LOD0, L_k), error_(k-1) + deviation(L_(k-1), L_k))`, an upper bound on its distance
/// from LOD0 that grows at every level. Every importer writes LOD0 alone, so `lod0` and each level have one LOD.
pub fn join(mut lod0: ImportedMesh, levels: Vec<ImportedMesh>) -> Result<ImportedMesh, LevelError> {
    debug_assert!(
        lod0.lods.len() == 1 && levels.iter().all(|level| level.lods.len() == 1),
        "importers write LOD0"
    );
    // A level's triangles are its submeshes', which are its index buffer's whole.
    let triangles_of = |mesh: &ImportedMesh| -> Vec<[u32; 3]> {
        (mesh.lods[0].submeshes.iter())
            .flat_map(|s| {
                mesh.indices[s.first_index as usize..(s.first_index + s.index_count) as usize]
                    .as_chunks::<3>()
                    .0
            })
            .copied()
            .collect()
    };
    lod0.lods[0].vertex_count = lod0.vertices.len() as u32;
    let (lod0_positions, lod0_triangles) = (rest_positions(&lod0, 0)?, triangles_of(&lod0));
    let (mut before_positions, mut before_triangles) = (lod0_positions.clone(), lod0_triangles.clone());
    let mut before_slots = used_slots(&lod0);
    let mut error = 0.0f32;
    for (index, level) in (1..).zip(levels) {
        let binds = checked_binds(&lod0, &level, index)?;
        let slots = used_slots(&level);
        if let Some(slot) = slots.iter().find(|slot| !before_slots.contains(slot)) {
            return Err(LevelError::SlotReturns { level: index, slot: slot.clone(), before: index - 1 });
        }
        let (positions, triangles) = (rest_positions(&level, index)?, triangles_of(&level));
        let step = deviation(&before_positions, &before_triangles, &positions, &triangles);
        if step == 0.0 {
            return Err(LevelError::SameShape { level: index, before: index - 1 });
        }
        error = deviation(&lod0_positions, &lod0_triangles, &positions, &triangles).max(error + step);
        (before_positions, before_triangles, before_slots) = (positions, triangles, slots);
        let first_vertex = lod0.vertices.len() as u32;
        let first_index = lod0.indices.len() as u32;
        let slot_of: Vec<u32> = (level.materials.iter())
            .map(|slot| lod0.materials.iter().position(|own| own.name == slot.name).expect("checked") as u32)
            .collect();
        let submeshes = (level.lods[0].submeshes.iter())
            .map(|submesh| Submesh {
                first_index: first_index + submesh.first_index,
                index_count: submesh.index_count,
                material: slot_of[submesh.material as usize],
            })
            .collect();
        lod0.lods.push(Lod { vertex_count: level.vertices.len() as u32, error, submeshes });
        lod0.indices.extend(level.indices.iter().map(|&index| first_vertex + index));
        let count = level.vertices.len();
        lod0.vertices.extend(level.vertices);
        lod0.authored_outline.resize(first_vertex as usize, false);
        lod0.authored_outline
            .extend(level.authored_outline.iter().copied().chain(std::iter::repeat(false)).take(count));
        if let (Some(skin), Some(theirs)) = (&mut lod0.skin, level.skin) {
            skin.weights.extend(theirs.weights.into_iter().map(|mut weights| {
                for (bind, &weight) in weights.binds.iter_mut().zip(&weights.weights) {
                    // Unused slots hold index 0 at weight 0, which stays 0 whatever LOD0's first entry.
                    *bind = if weight > 0.0 { binds[usize::from(*bind)] } else { 0 };
                }
                weights
            }));
        }
        for target in level.morph_targets {
            let ours = lod0.morph_targets.iter_mut().find(|ours| ours.name == target.name).expect("checked");
            ours.deltas.extend(
                target
                    .deltas
                    .into_iter()
                    .map(|delta| ImportedDelta { vertex: first_vertex + delta.vertex, ..delta }),
            );
        }
    }
    Ok(lod0)
}

/// LOD0 of a mesh [`join`] made, as its import was: the vertices and triangles before level 1's, alone, for what
/// identifies a mesh by its full detail (its authored geometry, which contacts bind to).
pub fn lod0(mesh: &ImportedMesh) -> ImportedMesh {
    let level1 = mesh.lods.get(1).map(|lod| &lod.submeshes);
    let first_index = level1.and_then(|submeshes| submeshes.iter().map(|s| s.first_index).min());
    let indices = first_index.map_or(mesh.indices.len(), |first| first as usize);
    // A far level's first vertex need not be referenced by its triangles.
    let vertices = if level1.is_some() { mesh.lods[0].vertex_count as usize } else { mesh.vertices.len() };
    let mut lod0 = mesh.clone();
    lod0.lods.truncate(1);
    lod0.indices.truncate(indices);
    lod0.vertices.truncate(vertices);
    lod0.authored_outline.truncate(vertices);
    lod0.foliage.truncate(vertices);
    if let Some(skin) = &mut lod0.skin {
        skin.weights.truncate(vertices);
    }
    for target in &mut lod0.morph_targets {
        target.deltas.retain(|delta| (delta.vertex as usize) < vertices);
    }
    lod0
}

/// How far apart two surfaces are, in their units: the farthest any vertex of either lies from the nearest point
/// of the other's triangles. Vertices are the samples, so it can miss a gap within a triangle, as the
/// simplifier's estimate can; a surface with no triangles is 0 away.
pub fn deviation(a: &[Vec3], a_triangles: &[[u32; 3]], b: &[Vec3], b_triangles: &[[u32; 3]]) -> f32 {
    let used = |positions: &[Vec3], triangles: &[[u32; 3]]| -> Vec<Vec3> {
        let mut seen = vec![false; positions.len()];
        for &index in triangles.iter().flatten() {
            seen[index as usize] = true;
        }
        positions.iter().zip(seen).filter(|(_, seen)| *seen).map(|(&p, _)| p).collect()
    };
    if a_triangles.is_empty() || b_triangles.is_empty() {
        return 0.0;
    }
    let (a_points, b_points) = (used(a, a_triangles), used(b, b_triangles));
    let from_b = TriangleGrid::new(b, b_triangles, &a_points);
    let from_a = TriangleGrid::new(a, a_triangles, &b_points);
    let farthest = |grid: &TriangleGrid<'_>, points: &[Vec3]| {
        points.iter().map(|&p| grid.distance(p)).fold(0.0, f32::max)
    };
    farthest(&from_b, &a_points).max(farthest(&from_a, &b_points))
}

/// Triangles bucketed on a uniform grid, for the nearest-point search [`deviation`] runs.
struct TriangleGrid<'a> {
    positions: &'a [Vec3],
    triangles: &'a [[u32; 3]],
    min: Vec3,
    cell: f32,
    size: [i64; 3],
    /// Each cell's triangles, x fastest.
    cells: Vec<Vec<u32>>,
}

impl<'a> TriangleGrid<'a> {
    /// The grid over `triangles` of `positions`, its bounds also holding `queries`, so a search starts inside.
    fn new(positions: &'a [Vec3], triangles: &'a [[u32; 3]], queries: &[Vec3]) -> Self {
        let corners = triangles.iter().flatten().map(|&index| positions[index as usize]);
        let (min, max) = corners
            .chain(queries.iter().copied())
            .fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(min, max), p| (min.min(p), max.max(p)));
        let extent = (max - min).max_element().max(f32::MIN_POSITIVE);
        // About one triangle a cell along each axis, at most 64 cells an axis: the integer cube root, since `cbrt`
        // isn't the same on every OS.
        let per_axis = (1..64u32).find(|n| (n * n * n) as usize >= triangles.len()).unwrap_or(64) as f32;
        let cell = extent / per_axis;
        let size = ((max - min) / cell).floor().to_array().map(|n| n as i64 + 1);
        let mut cells = vec![Vec::new(); (size[0] * size[1] * size[2]) as usize];
        let cell_of = |p: Vec3| ((p - min) / cell).floor().to_array().map(|n| n as i64);
        for (index, triangle) in (0..).zip(triangles) {
            let p = triangle.map(|corner| positions[corner as usize]);
            let (low, high) = (cell_of(p[0].min(p[1]).min(p[2])), cell_of(p[0].max(p[1]).max(p[2])));
            for z in low[2]..=high[2].min(size[2] - 1) {
                for y in low[1]..=high[1].min(size[1] - 1) {
                    for x in low[0]..=high[0].min(size[0] - 1) {
                        cells[((z * size[1] + y) * size[0] + x) as usize].push(index);
                    }
                }
            }
        }
        Self { positions, triangles, min, cell, size, cells }
    }

    /// The distance from `p` (inside the grid's bounds) to the nearest triangle: the cells in shells of growing
    /// radius around `p`'s, until a triangle found is nearer than any outside the shell can be.
    fn distance(&self, p: Vec3) -> f32 {
        let at = ((p - self.min) / self.cell).floor().to_array().map(|n| n as i64);
        let mut best = f32::INFINITY;
        let reach = self.size.into_iter().max().unwrap_or(1);
        for radius in 0..=reach {
            for z in at[2] - radius..=at[2] + radius {
                for y in at[1] - radius..=at[1] + radius {
                    for x in at[0] - radius..=at[0] + radius {
                        let shell = (x - at[0]).abs().max((y - at[1]).abs()).max((z - at[2]).abs()) == radius;
                        let inside = (0..3).all(|axis| (0..self.size[axis]).contains(&[x, y, z][axis]));
                        if !shell || !inside {
                            continue;
                        }
                        for &triangle in &self.cells[((z * self.size[1] + y) * self.size[0] + x) as usize] {
                            let [a, b, c] =
                                self.triangles[triangle as usize].map(|i| self.positions[i as usize]);
                            best = best.min((closest_point(p, a, b, c) - p).length());
                        }
                    }
                }
            }
            // Every triangle outside this shell is at least `radius` cells away.
            if best <= radius as f32 * self.cell {
                break;
            }
        }
        best
    }
}

/// The point of triangle `abc` nearest `p` (Ericson, "Real-Time Collision Detection", §5.1.5).
fn closest_point(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    if ab.cross(ac) == Vec3::ZERO {
        // A collapsed face covers its longest edge, or just one point. Evaluate this
        // projection in f64 so even a very short segment has a nonzero squared length.
        let [a, b, c, p] = [a, b, c, p].map(|point| point.as_dvec3());
        let (start, edge) = [(a, b - a), (a, c - a), (b, c - b)]
            .into_iter()
            .max_by(|(_, u), (_, v)| u.length_squared().total_cmp(&v.length_squared()))
            .unwrap();
        let length = edge.length_squared();
        if length == 0.0 {
            return start.as_vec3();
        }
        let t = ((p - start).dot(edge) / length).clamp(0.0, 1.0);
        return (start + edge * t).as_vec3();
    }
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denominator = 1.0 / (va + vb + vc);
    a + ab * (vb * denominator) + ac * (vc * denominator)
}

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
