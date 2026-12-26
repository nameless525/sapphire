//! Costume and skin variants (M6 W19): a mesh's other looks over its ranges (the pool's module docs,
//! "Variants"). A variant is a record of its own, cloned from its base's and kept apart from the ranges it
//! reads: the [`Sharing`] beside it says whose they are and what it draws over them, from which it is made
//! again whenever its base's record changes.

use super::{MeshHandle, MeshPool, MeshRecord, SubmeshMaterial};
use crate::RenderError;
use crate::materials::MaterialHandle;

/// What a slot of a variant's base draws instead ([`crate::Renderer::upload_mesh_variant`]): a slot it doesn't
/// name draws its base's material, whatever that is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariantSlot {
    /// Another material.
    Material(MaterialHandle),
    /// Nothing: the slot's submesh isn't drawn at any level.
    Hidden,
}

/// A variant's slot, resolved for drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotChoice {
    Base,
    Material(SubmeshMaterial),
    Hidden,
}

/// What a variant draws over its base's ranges.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Sharing {
    /// The mesh whose ranges it reads, which keeps them while any variant does.
    pub owner: MeshHandle,
    /// Per slot of the owner.
    pub choices: Vec<SlotChoice>,
}

impl MeshPool {
    /// Adds a variant of mesh `base` drawing `choices`, one per slot of it: a record over the base's ranges,
    /// which adds nothing to the buffers. A variant of a variant is one of its base, its choices laid over the
    /// first's.
    pub(crate) fn share(
        &mut self,
        base: MeshHandle,
        choices: &[SlotChoice],
    ) -> Result<MeshHandle, RenderError> {
        if !self.is_current(base) {
            return Err(RenderError::UnknownMesh(base));
        }
        let slots = self.records[base.index()].slots.len();
        if choices.len() != slots {
            return Err(RenderError::MaterialCount { slots, handles: choices.len() });
        }
        if self.free_records.is_empty() && u32::try_from(self.records.len()).is_err() {
            return Err(RenderError::MeshPoolFull("meshes"));
        }
        let (owner, choices) = match &self.shared[base.index()] {
            Some(sharing) => (
                sharing.owner,
                sharing
                    .choices
                    .iter()
                    .zip(choices)
                    .map(|(&under, &over)| if over == SlotChoice::Base { under } else { over })
                    .collect(),
            ),
            None => (base, choices.to_vec()),
        };
        let record = derive(&self.records[owner.index()], &choices);
        Ok(self.add_record(record, Some(Sharing { owner, choices })))
    }

    /// Whether `handle` is a current variant.
    pub(crate) fn is_variant(&self, handle: MeshHandle) -> bool {
        self.is_current(handle) && self.shared[handle.index()].is_some()
    }

    /// The current variants over mesh `owner`'s ranges.
    pub(crate) fn variants_of(&self, owner: MeshHandle) -> Vec<MeshHandle> {
        (self.shared.iter().enumerate())
            .filter(|(_, sharing)| sharing.as_ref().is_some_and(|sharing| sharing.owner == owner))
            .map(|(index, _)| MeshHandle { index: index as u32, generation: self.generations[index] })
            .collect()
    }

    /// Materials that will still override a slot after replacing the base.
    pub(crate) fn variant_materials(&self, owner: MeshHandle) -> impl Iterator<Item = MaterialHandle> {
        self.shared
            .iter()
            .flatten()
            .filter(move |sharing| sharing.owner == owner)
            .flat_map(|sharing| &sharing.choices)
            .filter_map(|choice| match choice {
                SlotChoice::Material(material) => Some(material.handle),
                SlotChoice::Base | SlotChoice::Hidden => None,
            })
    }

    /// Makes variant `handle` again from its base's record as it is now (its base replaced, or adopted another
    /// record), and returns the record it had.
    pub(crate) fn rederive(&mut self, handle: MeshHandle) -> MeshRecord {
        let sharing = self.shared[handle.index()].as_ref().expect("a current variant");
        let record = derive(&self.records[sharing.owner.index()], &sharing.choices);
        std::mem::replace(&mut self.records[handle.index()], record)
    }

    /// Which of the current records are variants, by index: for a compaction, which moves them with their
    /// bases.
    pub(super) fn owners(&self) -> Vec<(usize, MeshHandle)> {
        (self.shared.iter().enumerate())
            .filter_map(|(index, sharing)| Some((index, sharing.as_ref()?.owner)))
            .collect()
    }
}

/// A variant's record over `base`'s: the same ranges, each slot drawn by its choice, a hidden slot's submesh
/// left out of every level (each level is in LOD0's order, so they stay aligned) and out of the texel
/// densities, which follow that order too. A hidden slot keeps the base's material in its slot record, as its
/// use, which is counted for every slot alike; no slot is embedded, since the base's embedded materials are
/// the base's to free.
fn derive(base: &MeshRecord, choices: &[SlotChoice]) -> MeshRecord {
    let mut record = base.clone();
    let submeshes = base.lods.first().map_or(0, Vec::len);
    let mut kept = vec![true; submeshes];
    let mut materials: Vec<Option<SubmeshMaterial>> = vec![None; submeshes];
    for (slot, &choice) in record.slots.iter_mut().zip(choices) {
        slot.embedded = false;
        let drawn = match choice {
            SlotChoice::Base => Some(slot.material),
            SlotChoice::Material(material) => {
                slot.material = material;
                Some(material)
            }
            SlotChoice::Hidden => None,
        };
        if let Some(at) = slot.submesh.map(usize::from).filter(|&at| at < submeshes) {
            kept[at] = drawn.is_some();
            materials[at] = drawn;
        }
    }
    for lod in &mut record.lods {
        for (submesh, material) in lod.iter_mut().zip(&materials) {
            if let Some(material) = material {
                submesh.material = *material;
            }
        }
        retain_kept(lod, &kept);
    }
    for level in &mut record.texel_density.levels {
        retain_kept(level, &kept);
    }
    let mut next = 0;
    let places: Vec<Option<u16>> = kept
        .iter()
        .map(|&kept| {
            kept.then(|| {
                next += 1;
                next - 1
            })
        })
        .collect();
    for slot in &mut record.slots {
        slot.submesh = slot.submesh.and_then(|at| places.get(usize::from(at)).copied().flatten());
    }
    // A tree's canopy proxy (M6 G3) stands in for its leaves' slot, the one whose material it was cooked
    // with: gone when that slot is hidden, drawn with its choice (its wind response) when it is swapped.
    record.proxy = base.proxy.and_then(|mut proxy| {
        let slot = base.slots.iter().position(|slot| slot.material == proxy.material);
        match slot.and_then(|slot| choices.get(slot)) {
            Some(SlotChoice::Hidden) => None,
            Some(&SlotChoice::Material(material)) => {
                proxy.material = material;
                Some(proxy)
            }
            Some(SlotChoice::Base) | None => Some(proxy),
        }
    });
    record
}

/// Keeps the entries of `list` whose place `kept` marks; one past its end is kept.
fn retain_kept<T>(list: &mut Vec<T>, kept: &[bool]) {
    let mut at = 0;
    list.retain(|_| {
        at += 1;
        kept.get(at - 1).copied().unwrap_or(true)
    });
}

#[cfg(test)]
mod tests {
    use sapphire_assets::mesh::PositionFormat;

    use super::*;
    use crate::bounds::Sphere;
    use crate::gpu_types::Dequantize;
    use crate::mesh_pool::{MeshStreams, Placement, SlotRecord, SubmeshDraw};

    fn material(slot: u32) -> SubmeshMaterial {
        SubmeshMaterial { handle: MaterialHandle::from_raw(slot), slot }
    }

    /// Three slots, their submeshes at LOD0 in the order 2, 0, 1, and a coarser level that lost slot 1's.
    fn base() -> MeshRecord {
        let draw = |first_index, index_count, slot| SubmeshDraw {
            first_index,
            index_count,
            material: material(slot),
        };
        let slot = |slot, submesh| SlotRecord { material: material(slot), embedded: slot == 0, submesh };
        MeshRecord {
            streams: MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex: 0 },
            dequantize: Dequantize {
                position_offset: [0.0; 3],
                position_scale: [1.0; 3],
                uv_transform: [0.0; 4],
            },
            lods: vec![
                vec![draw(0, 6, 2), draw(6, 9, 0), draw(15, 3, 1)],
                vec![draw(18, 3, 2), draw(21, 3, 0), draw(15, 0, 1)],
            ],
            texel_density: crate::coverage::TexelDensity {
                levels: vec![vec![1.0, 2.0, 3.0], vec![1.0, 2.0, 3.0]],
                local_box: None,
            },
            lod_vertices: vec![9, 6],
            lod_errors: vec![0.0, 0.01],
            placement: Placement { vertices: (0, 9), indices: (0, 24), foliage: (0, 0) },
            slots: vec![slot(0, Some(1)), slot(1, Some(2)), slot(2, Some(0))],
            bounds: Sphere::around([[0.0; 3], [1.0; 3]]),
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage: None,
            proxy: None,
        }
    }

    #[test]
    fn a_variant_draws_its_choices_over_the_same_indices() {
        let other = material(7);
        let base = base();
        let variant = derive(&base, &[SlotChoice::Material(other), SlotChoice::Hidden, SlotChoice::Base]);
        assert_eq!(variant.placement, base.placement, "the same ranges");
        assert_eq!(variant.streams, base.streams);
        // Slot 1's submesh, last at LOD0, is gone from every level; slot 0's draws with its new material.
        let lod0: Vec<_> = variant.lods[0].iter().map(|draw| (draw.first_index, draw.material)).collect();
        assert_eq!(lod0, [(0, material(2)), (6, other)]);
        assert_eq!(variant.lods[1].len(), 2, "aligned with LOD0");
        assert_eq!(variant.lods[1][1].material, other);
        assert_eq!(variant.texel_density.levels, [vec![1.0, 2.0], vec![1.0, 2.0]]);
        let slots: Vec<_> =
            variant.slots.iter().map(|slot| (slot.material, slot.embedded, slot.submesh)).collect();
        assert_eq!(
            slots,
            [(other, false, Some(1)), (material(1), false, None), (material(2), false, Some(0))]
        );
    }

    #[test]
    fn hiding_the_first_submesh_renumbers_the_rest() {
        let variant = derive(&base(), &[SlotChoice::Base, SlotChoice::Base, SlotChoice::Hidden]);
        let lod0: Vec<_> = variant.lods[0].iter().map(|draw| draw.material).collect();
        assert_eq!(lod0, [material(0), material(1)]);
        let places: Vec<_> = variant.slots.iter().map(|slot| slot.submesh).collect();
        assert_eq!(places, [Some(0), Some(1), None]);
    }

    /// M6 G3: a canopy proxy follows its leaves' slot, the one whose material it draws with.
    #[test]
    fn a_canopy_proxy_follows_its_slot_s_choice() {
        let proxy = SubmeshDraw { first_index: 24, index_count: 3, material: material(1) };
        let base = MeshRecord { proxy: Some(proxy), ..base() };
        let kept = derive(&base, &[SlotChoice::Hidden, SlotChoice::Base, SlotChoice::Base]);
        assert_eq!(kept.proxy, Some(proxy), "another slot hidden");
        let hidden = derive(&base, &[SlotChoice::Base, SlotChoice::Hidden, SlotChoice::Base]);
        assert_eq!(hidden.proxy, None, "its slot hidden");
        let other = material(7);
        let swapped = derive(&base, &[SlotChoice::Base, SlotChoice::Material(other), SlotChoice::Base]);
        assert_eq!(swapped.proxy, Some(SubmeshDraw { material: other, ..proxy }), "its slot's material");
    }
}
