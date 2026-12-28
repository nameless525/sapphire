//! Importers: source formats → engine-neutral intermediates: an
//! [`ImportedMesh`] for meshes (glTF, FBX), a
//! [`SourceImage`](image::SourceImage) for textures, and for VRM characters a mesh plus a
//! [`CharacterRig`](sapphire_assets::rig::CharacterRig). Animation sources (glTF, FBX, VRMA and BVH
//! motion capture) feed the clip cook ([`crate::clip`]) instead.
//!
//! Importers only translate what the source authored (geometry, materials, skins, morph
//! targets and outline normals in one object space; pixels; a VRM's humanoid, expressions,
//! spring bones and constraints). Derived data is later stages' job: outline normals in
//! [`bake`](crate::bake), vertex order and LODs in [`optimize`](crate::optimize), mip chains in
//! the texture cook ([`texture`](crate::texture)). Each importer has a
//! [`Stage`](crate::cache::Stage) whose version is part of the content cache key, and lists the
//! other files it reads, which are too. The mesh importers agree on what a mesh is: one object
//! space (+Y up, meters, facing +Z), a material slot per source material named the same way
//! (`slot_names`), the same generated material family, and the same skin and morph limits, so
//! a scene exported from Blender as glTF and as FBX imports to the same mesh.

use ::gltf::texture::WrappingMode;

use crate::mesh::ImportedMesh;

pub mod bvh;
pub mod fbx;
pub mod gltf;
pub mod image;
pub mod vrm;
pub mod vrma;

/// A skeleton reserves u16::MAX for a missing parent, while a bind palette can use every index.
fn joint_index(count: usize) -> Option<u16> {
    (count < sapphire_assets::skeleton::MAX_JOINTS).then_some(count as u16)
}

#[test]
fn the_last_joint_index_leaves_room_for_the_root_sentinel() {
    assert_eq!(joint_index(65_534), Some(65_534));
    assert_eq!(joint_index(65_535), None);
}

/// The material slot of faces without a material: glTF's default material, or an FBX mesh with
/// none.
pub(crate) const DEFAULT_SLOT: &str = "#default";

/// The slot name of each of a source's materials, by index: its own name unless another material
/// shares it (`<name>#<index>`), `#<index>` for an unnamed one, and unique against each other and
/// [`DEFAULT_SLOT`].
pub(crate) fn slot_names(names: &[Option<&str>]) -> Vec<String> {
    let mut slots: Vec<String> = names
        .iter()
        .enumerate()
        .map(|(index, name)| match name {
            Some(name) if names.iter().filter(|other| *other == &Some(*name)).count() == 1 => {
                (*name).to_owned()
            }
            Some(name) => format!("{name}#{index}"),
            None => format!("#{index}"),
        })
        .collect();
    // A literal name can still match a made-up one (`Plain#1`, `#default`): suffix the clashing
    // names with their index until every name, and the default material's, is unique. Each pass
    // makes the clashing names longer and distinct from one another, so this ends.
    loop {
        let clashing: Vec<usize> = (0..slots.len())
            .filter(|&index| {
                slots[index] == DEFAULT_SLOT || slots.iter().filter(|name| **name == slots[index]).count() > 1
            })
            .collect();
        if clashing.is_empty() {
            return slots;
        }
        for index in clashing {
            slots[index] = format!("{}#{index}", slots[index]);
        }
    }
}

/// A texture as its file samples it: its name, and how it goes on past its edges in U and V.
pub(crate) type WrappedTexture = (String, [WrappingMode; 2]);

/// How far outside 0 to 1 a texture coordinate is still taken as on the edge, for rounding: about a texel of a map
/// 1024 a side.
const EDGE_SLACK: f32 = 1e-3;

/// What `check`'s `texture-wrap` says of material slot `slot` of `mesh`, whose file gives it `textures`. Every
/// material map repeats, so a clamped or mirrored one draws differently wherever the slot's texture coordinates
/// leave 0 to 1; `None` if none does.
pub(crate) fn lost_wrap(mesh: &ImportedMesh, slot: u32, textures: &[WrappedTexture]) -> Option<String> {
    let (mut low, mut high) = ([f32::INFINITY; 2], [f32::NEG_INFINITY; 2]);
    let submeshes = mesh.lods.iter().flat_map(|lod| &lod.submeshes);
    for submesh in submeshes.filter(|submesh| submesh.material == slot) {
        let first = submesh.first_index as usize;
        for &index in &mesh.indices[first..first + submesh.index_count as usize] {
            let uv = mesh.vertices[index as usize].uv;
            low = std::array::from_fn(|axis| low[axis].min(uv[axis]));
            high = std::array::from_fn(|axis| high[axis].max(uv[axis]));
        }
    }
    let mut lost: Vec<String> = Vec::new();
    for (name, wrap) in textures {
        for (axis, axis_name) in ["U", "V"].into_iter().enumerate() {
            let does = match wrap[axis] {
                WrappingMode::Repeat => continue,
                WrappingMode::ClampToEdge => "clamped",
                WrappingMode::MirroredRepeat => "mirrored",
            };
            if low[axis] >= -EDGE_SLACK && high[axis] <= 1.0 + EDGE_SLACK {
                continue;
            }
            let (low, high) = (low[axis], high[axis]);
            let one =
                format!("texture `{name}` is {does} in {axis_name}, where its UVs run {low:.3} to {high:.3}");
            if !lost.contains(&one) {
                lost.push(one);
            }
        }
    }
    (!lost.is_empty()).then(|| {
        format!(
            "material {}: {}, but every material map repeats, so the image tiles past its edge: keep the UVs \
             within 0 to 1, or paint what lies past the edge into the image",
            mesh.materials[slot as usize].name,
            lost.join("; "),
        )
    })
}

/// Which of a source's mesh nodes an import reads (M6 C14): all of them, as every import always has, or one
/// authored level's ([`crate::authored_levels`]), a node's level being what [`level_suffix`] or an FBX level group
/// gives it, or its parent's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Levels {
    All,
    Only(u32),
}

/// The level a node's name gives (M6 C14): `n` for a name ending in `_LOD<n>`, `n` in decimal digits. `None` for any
/// other name, `Body_lod1` and `Body_LOD` among them.
pub fn level_suffix(name: &str) -> Option<u32> {
    let (_, digits) = name.rsplit_once("_LOD")?;
    (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())).then(|| digits.parse().ok())?
}

/// Whether `name` looks like a level's but isn't one: `_lod<n>` or `_Lod<n>`, which [`level_suffix`] reads as
/// no level (it wants capitals), so the node is LOD0's.
pub fn level_near_miss(name: &str) -> bool {
    let Some(at) = name.to_ascii_lowercase().rfind("_lod") else { return false };
    let digits = &name[at + 4..];
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) && level_suffix(name).is_none()
}

#[cfg(test)]
mod level_tests {
    use super::{level_near_miss, level_suffix};

    #[test]
    fn a_near_miss_is_a_levels_name_in_the_wrong_case() {
        assert!(level_near_miss("Body_lod1") && level_near_miss("Body_Lod12"));
        assert!(!level_near_miss("Body_LOD1") && !level_near_miss("Body_lod") && !level_near_miss("Body"));
    }

    #[test]
    fn a_level_is_the_names_last_lod_suffix() {
        assert_eq!(level_suffix("Body_LOD1"), Some(1));
        assert_eq!(level_suffix("Body_LOD0"), Some(0));
        assert_eq!(level_suffix("Hair_LOD_LOD12"), Some(12));
        for name in
            ["Body", "Body_LOD", "Body_lod1", "Body_LOD1a", "Body_LOD-1", "LOD1", "Body_LOD99999999999"]
        {
            assert_eq!(level_suffix(name), None, "{name}");
        }
    }
}
