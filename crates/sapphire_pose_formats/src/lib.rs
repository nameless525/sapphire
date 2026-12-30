//! Character animation formats shared by the CPU evaluator, the ragdolls and the asset server.
//!
//! The evaluator reads these archives without loading mesh, texture, audio or pack code.
//! `sapphire_assets` re-exports the modules and owns mesh access, pack dispatch and residency.
//! Both the versioned roots and their reflected fields keep their original type paths.

pub mod clip;
pub mod graph;
pub mod ragdoll;
pub mod rig;
pub mod skeleton;

use sapphire_serialize::AssetId;

/// The index ranges needed to check a clip or rig against a mesh.
/// Implemented by `sapphire_assets::mesh::ArchivedMesh`.
pub trait PoseMesh {
    /// Zero for an unskinned mesh.
    fn joint_count(&self) -> usize;
    fn morph_target_count(&self) -> usize;
    fn material_slot_count(&self) -> usize;
}
