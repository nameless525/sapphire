//! Validate the indices that cross from animation data into a cooked mesh.
//! Only the pairing needs the mesh format. Sampling uses the skeleton and skin bindings alone.

use super::ArchivedMesh;
use crate::clip::{ArchivedClip, ClipError};
use crate::rig::{ArchivedCharacterRig, RigError};

impl ArchivedClip {
    /// Checks that `mesh` is the one this clip's weights were cooked for: the same number of
    /// morph targets. A clip with no weights fits any mesh.
    pub fn check_mesh(&self, mesh: &ArchivedMesh) -> Result<(), ClipError> {
        let (expected, found) = (self.morph_target_count.to_native() as usize, mesh.morph_targets.len());
        if self.weights.is_empty() || expected == found {
            return Ok(());
        }
        Err(ClipError::Mismatch {
            expected: format!("a mesh of {expected} morph targets"),
            found: found.to_string(),
        })
    }
}

impl ArchivedCharacterRig {
    /// Checks that `mesh` is the mesh this rig was cooked with, as far as the rig's indices go:
    /// the same number of joints, morph targets and material slots.
    pub fn check_mesh(&self, mesh: &ArchivedMesh) -> Result<(), RigError> {
        let joints = mesh.skin.as_ref().map_or(0, |skin| skin.joint_count.to_native() as usize);
        let found = [joints, mesh.morph_targets.len(), mesh.materials.len()];
        let expected = [self.joint_count, self.morph_target_count, self.material_slot_count]
            .map(|count| count.to_native() as usize);
        if expected == found {
            return Ok(());
        }
        let describe = |[joints, targets, slots]: [usize; 3]| {
            format!("{joints} joints, {targets} morph targets and {slots} material slots")
        };
        Err(RigError::MeshMismatch { expected: describe(expected), found: describe(found) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::{Clip, DEFAULT_RATE, WeightRange, WeightTrack};
    use crate::material::{AnimeCharacterMaterial, Material};
    use crate::mesh::{
        AlignedVec, Influences, MaterialSlot, Mesh, MorphTarget, PositionFormat, Skin, SkinBind, Submesh,
        Vertex, VertexInfluence,
    };
    use crate::rig::CharacterRig;
    use crate::texture::Swizzle;

    /// A one-triangle mesh with `joints` joints, `targets` morph targets and `slots` slots.
    fn mesh(joints: usize, targets: usize, slots: usize) -> AlignedVec {
        let vertex = Vertex { normal: [0.0, 0.0, 1.0], outline_normal: [0.0, 0.0, 1.0], ..Vertex::default() };
        let swizzles = [Swizzle::IDENTITY; AnimeCharacterMaterial::TEXTURE_SLOTS.len()];
        let material = Material::from_document(&AnimeCharacterMaterial::default(), &swizzles).unwrap();
        let materials =
            (0..slots).map(|slot| MaterialSlot::embedded(format!("#{slot}"), material.clone())).collect();
        let submeshes = vec![Submesh { first_index: 0, index_count: 3, material: 0 }];
        let mut mesh =
            Mesh::from_vertices(&[vertex; 3], vec![0, 1, 2], submeshes, materials, PositionFormat::Float32);
        if joints > 0 {
            let identity =
                [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
            mesh.skin = Some(Skin {
                skeleton: None,
                joint_count: joints as u32,
                binds: vec![SkinBind { joint: 0, inverse_bind_matrix: identity }],
                influences: Influences::pack(
                    &[VertexInfluence { binds: [0; 4], weights: [255, 0, 0, 0] }; 3],
                    1,
                ),
            });
        }
        mesh.morph_targets = (0..targets)
            .map(|target| MorphTarget {
                name: format!("t{target}"),
                default_weight: 0.0,
                first_delta: 0,
                delta_count: 0,
            })
            .collect();
        mesh.to_cooked().unwrap()
    }

    #[test]
    fn a_rig_pairs_only_with_a_mesh_of_its_shape() {
        let bytes = CharacterRig {
            joint_count: 20,
            morph_target_count: 3,
            material_slot_count: 2,
            ..CharacterRig::default()
        }
        .to_cooked()
        .unwrap();
        let rig = CharacterRig::read(&bytes).unwrap();
        let fits = mesh(20, 3, 2);
        rig.check_mesh(Mesh::read(&fits).unwrap()).unwrap();
        for (joints, targets, slots) in [(19, 3, 2), (20, 2, 2), (20, 3, 3), (0, 3, 2)] {
            let other = mesh(joints, targets, slots);
            let error = rig.check_mesh(Mesh::read(&other).unwrap()).unwrap_err();
            assert!(matches!(error, RigError::MeshMismatch { .. }), "{error}");
            assert!(error.to_string().contains("20 joints, 3 morph targets and 2 material slots"), "{error}");
        }
    }

    #[test]
    fn only_weight_tracks_require_matching_morph_target_counts() {
        let clip = Clip {
            morph_target_count: 1,
            rate: DEFAULT_RATE,
            weights: vec![WeightTrack {
                target: 0,
                count: 1,
                first: 0,
                range: WeightRange::enclosing([1.0]),
            }],
            weight_ticks: vec![0],
            weight_keys: vec![0],
            ..Clip::default()
        };
        let bytes = clip.to_cooked().unwrap();
        let clip = Clip::read(&bytes).unwrap();
        let fits = mesh(0, 1, 1);
        clip.check_mesh(Mesh::read(&fits).unwrap()).unwrap();
        let other = mesh(0, 2, 1);
        let other = Mesh::read(&other).unwrap();
        assert!(matches!(clip.check_mesh(other), Err(ClipError::Mismatch { .. })));
        let unweighted = Clip { rate: DEFAULT_RATE, ..Clip::default() }.to_cooked().unwrap();
        Clip::read(&unweighted).unwrap().check_mesh(other).unwrap();
    }
}
