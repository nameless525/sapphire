//! The kept draw list (M6 J6b, spec §5.12 "Scene and draws"): an instance added, removed or given another mesh
//! patches the list in place rather than rebuilding it whole, and the patched list is the one a rebuild would
//! make, record for record ([`DrawList::patch`]).
//!
//! A rebuild walks every live slot, asks each submesh's material for its variant and sorts every group the views
//! sort; J6's spans read it at 86.5 to 142.9 µs at p95 over `fight-ships`' rebuilds in a loaded dev build. A
//! patch lists only the changed instances (with the rebuild's own [`list_instance`]), then merges them in:
//!
//! - **Records keep slot order,** so a changed instance's records go where its slot falls, and every record after
//!   the first change moves by what the changes before it took out and put in. Each group (format or deformed,
//!   then variant) keeps the records' order, so it is merged from its first record at or past the first change:
//!   the changed slots' commands taken out, the fresh ones put in by record, the rest renumbered. A group with
//!   nothing taken out or put in is renumbered in place, or left alone if no record moved.
//! - **Orders are sorted again only where records were taken out or put in** ([`Orders::build_group`]). A group
//!   only renumbered keeps its order: renumbering keeps every record's order, and a rank is a record
//!   ([`Orders::renumber_ranks`]). Eyes' layers are sorted again by layer and record where they changed, as a
//!   rebuild sorts them.
//! - **Only the changed records are uploaded:** from the first change to the last when no record moved, else from
//!   the first change to the list's end, since every record after it moved ([`DrawList::patch`]'s range).
//!
//! A character starting or stopping its fade is patched like a change of mesh: its slot is listed again, its records
//! moving between variants though its slot doesn't, and its count of faded draws with it. What a patch doesn't follow
//! still rebuilds whole, as before J6b, and says why ([`DrawListRebuild`]): meshes moved in the pool, a material's
//! surface variant, eye layer or reflection, an empty list (every load's first), a list at its limits (instances
//! past the records' limit, or a changed slot past the instances'), and a patch that takes out and puts in more
//! than a quarter of the list's records ([`PATCH_SHARE`]), which is most of a rebuild's walk anyway. The arm `RenderSettings::patch_draw_list` off restores the
//! path before J6b exactly: every change rebuilds, and a mesh upload too.
//!
//! [`Orders::build_group`]: crate::draw::Orders::build_group
//! [`Orders::renumber_ranks`]: crate::draw::Orders::renumber_ranks

use std::iter;
use std::ops::Range;

use sapphire_assets::material::{MaterialFamily, MaterialFlags};

use super::{
    DeformedDraw, DrawCommand, DrawLimits, DrawList, DrawListRebuild, InstanceSlots, Sink, list_instance,
    to_u32,
};
use crate::gpu_types::DrawData;
use crate::materials::MaterialHandle;
use crate::mesh_pool::MeshRecord;
use crate::pipelines::{Shading, SurfaceVariant};
use crate::view_cull::CullCandidate;

/// A patch that would take out and put in more records than one part in this many of the list's rebuilds it whole
/// instead: past a quarter, merging the moved records costs about what a rebuild's walk does, and the first list of
/// a load (every record put in) is a rebuild.
pub(crate) const PATCH_SHARE: usize = 4;

const VARIANTS: usize = SurfaceVariant::ALL.len();

/// What a patch works in, kept with its list so a warm patch allocates nothing.
#[derive(Debug)]
pub(super) struct Scratch {
    /// The changed instances' fresh records, numbered as the patched list numbers them, with their commands,
    /// deformed draws, cull candidates and cut draws, as [`list_instance`] lists them.
    draws: Vec<DrawData>,
    commands: [[Vec<DrawCommand>; VARIANTS]; 2],
    deformed: [Vec<DeformedDraw>; VARIANTS],
    cullable: Vec<CullCandidate>,
    cut_draws: Vec<u32>,
    /// Per changed instance, in slot order.
    spans: Vec<Span>,
    /// Per slot: the patch changes the instance there.
    marked: Vec<bool>,
    /// The last patch's fresh records' materials in the anime character family's variants, and whether it took
    /// any record out: what decides whether the list still draws a reflective character material.
    characters: Vec<MaterialHandle>,
    took: bool,
    /// A list's tail, moved out while it is merged.
    tail_draws: Vec<DrawData>,
    tail_commands: Vec<DrawCommand>,
    tail_deformed: Vec<DeformedDraw>,
    tail_cullable: Vec<(CullCandidate, u32)>,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            draws: Vec::new(),
            commands: [(); 2].map(|_| std::array::from_fn(|_| Vec::new())),
            deformed: std::array::from_fn(|_| Vec::new()),
            cullable: Vec::new(),
            cut_draws: Vec::new(),
            spans: Vec::new(),
            marked: Vec::new(),
            characters: Vec::new(),
            took: false,
            tail_draws: Vec::new(),
            tail_commands: Vec::new(),
            tail_deformed: Vec::new(),
            tail_cullable: Vec::new(),
        }
    }
}

impl Scratch {
    fn sink(&mut self) -> Sink<'_> {
        Sink {
            draws: &mut self.draws,
            commands: &mut self.commands,
            deformed: &mut self.deformed,
            cullable: &mut self.cullable,
            cut_draws: &mut self.cut_draws,
        }
    }

    fn clear(&mut self) {
        self.draws.clear();
        self.commands.iter_mut().flatten().for_each(Vec::clear);
        self.deformed.iter_mut().for_each(Vec::clear);
        self.cullable.clear();
        self.cut_draws.clear();
        self.spans.clear();
        self.characters.clear();
        self.took = false;
    }
}

/// A changed instance's records: where they were in the list, and where they are after the patch.
#[derive(Clone, Debug)]
struct Span {
    old: Range<u32>,
    new: Range<u32>,
}

/// Where an unchanged record numbered `record` before a patch is numbered after it, given the changed instances'
/// `spans`: moved by what the changes before it took out and put in.
fn renumber(spans: &[Span], record: u32) -> u32 {
    let before = spans.partition_point(|span| span.old.end <= record);
    match before.checked_sub(1).map(|last| &spans[last]) {
        Some(span) => record - span.old.end + span.new.end,
        None => record,
    }
}

/// A command or deformed draw, as a patch merges its group.
trait Drawn {
    fn slot(&self) -> u32;
    fn record(&self) -> u32;
    fn record_mut(&mut self) -> &mut u32;
    fn material(&self) -> MaterialHandle;
}

impl Drawn for DrawCommand {
    fn slot(&self) -> u32 {
        self.slot
    }
    fn record(&self) -> u32 {
        self.draw_id
    }
    fn record_mut(&mut self) -> &mut u32 {
        &mut self.draw_id
    }
    fn material(&self) -> MaterialHandle {
        self.material
    }
}

impl Drawn for DeformedDraw {
    fn slot(&self) -> u32 {
        self.slot
    }
    fn record(&self) -> u32 {
        self.draw_id
    }
    fn record_mut(&mut self) -> &mut u32 {
        &mut self.draw_id
    }
    fn material(&self) -> MaterialHandle {
        self.material
    }
}

/// How a patch changes one group.
struct Merge<'a> {
    spans: &'a [Span],
    marked: &'a [bool],
    /// The first record a change took out or put in, numbered as before the patch and after it alike.
    from: u32,
    /// Some record moved: the changes before it took out other than they put in.
    moved: bool,
}

impl Merge<'_> {
    /// Merges `fresh` into `group`, whose records come in order, taking out the changed instances' and renumbering
    /// the rest, with `tail` for scratch. Returns whether it took out or put in any.
    fn group<T: Drawn>(&self, group: &mut Vec<T>, fresh: &mut Vec<T>, tail: &mut Vec<T>) -> bool {
        let first = group.partition_point(|drawn| drawn.record() < self.from);
        if fresh.is_empty() && !group[first..].iter().any(|drawn| self.marked[drawn.slot() as usize]) {
            if self.moved {
                for drawn in &mut group[first..] {
                    *drawn.record_mut() = renumber(self.spans, drawn.record());
                }
            }
            return false;
        }
        tail.clear();
        tail.extend(group.drain(first..));
        let mut fresh = fresh.drain(..).peekable();
        for mut drawn in tail.drain(..) {
            if self.marked[drawn.slot() as usize] {
                continue;
            }
            *drawn.record_mut() = renumber(self.spans, drawn.record());
            while let Some(new) = fresh.next_if(|new| new.record() < drawn.record()) {
                group.push(new);
            }
            group.push(drawn);
        }
        group.extend(fresh);
        true
    }

    /// [`Self::group`] for an eye's layers, which come in their `layer`'s order and then by record, as a rebuild
    /// sorts them; a group with nothing taken out or put in keeps its order.
    fn layers<T: Drawn>(
        &self,
        group: &mut Vec<T>,
        fresh: &mut Vec<T>,
        layer: &impl Fn(MaterialHandle) -> u32,
    ) -> bool {
        let before = group.len();
        group.retain(|drawn| !self.marked[drawn.slot() as usize]);
        if self.moved {
            for drawn in group.iter_mut() {
                *drawn.record_mut() = renumber(self.spans, drawn.record());
            }
        }
        if group.len() == before && fresh.is_empty() {
            return false;
        }
        group.append(fresh);
        group.sort_unstable_by_key(|drawn| (layer(drawn.material()), drawn.record()));
        true
    }
}

impl DrawList {
    /// Patches the list for the instances in `changed` (slots, sorted and each once): those added, removed or given
    /// another mesh since it was built, with `meshes`, `material_kind`, `layer` and `limits` as [`Self::build`]
    /// takes them. Returns the records that changed, numbered as after the patch, which are all that need
    /// uploading; or why not, leaving the list as it was, where a patch doesn't hold and [`Self::build`] must: the
    /// list is empty, at its limits or would pass them, or the patch takes out and puts in more than a
    /// [`PATCH_SHARE`] part of the list's records. What it leaves is what [`Self::build`] would make from `slots`.
    /// It keeps the fresh character records' materials and whether it took any record out, for
    /// [`Self::patched_characters`].
    pub(crate) fn patch(
        &mut self,
        meshes: &[MeshRecord],
        material_kind: impl Fn(MaterialHandle) -> (MaterialFamily, MaterialFlags),
        layer: impl Fn(MaterialHandle) -> u32,
        slots: &InstanceSlots,
        limits: DrawLimits,
        changed: &[u32],
    ) -> Result<Range<u32>, DrawListRebuild> {
        profiling::scope!("DrawList::patch");
        debug_assert!(
            changed.is_sorted() && changed.windows(2).all(|pair| pair[0] != pair[1]),
            "{changed:?}"
        );
        let Some(&last) = changed.last() else { return Ok(0..0) };
        if self.draws.is_empty() {
            return Err(DrawListRebuild::First);
        }
        if self.over_limit > 0 || last >= limits.slots {
            return Err(DrawListRebuild::Limit);
        }
        let Self {
            draws,
            commands,
            deformed,
            foliage_instances,
            faded,
            cullable,
            orders,
            cut_draws,
            scratch,
            ..
        } = self;
        scratch.clear();
        // The changed instances' fresh records, numbered where they'll fall.
        let (mut taken, mut moved_by) = (0, 0i64);
        for &slot in changed {
            let start = draws.partition_point(|draw| draw.instance < slot);
            let end = start + draws[start..].partition_point(|draw| draw.instance == slot);
            let new_start = u32::try_from(start as i64 + moved_by).expect("records fit the u32 GPU indices");
            let before = scratch.draws.len();
            if let Some(mesh) = slots.mesh(slot)
                && let Some(record) = meshes.get(mesh.index())
            {
                list_instance(
                    &mut scratch.sink(),
                    (slot, mesh, record),
                    slots.cut(slot),
                    new_start,
                    &material_kind,
                );
            }
            let put = scratch.draws.len() - before;
            scratch
                .spans
                .push(Span { old: to_u32(start)..to_u32(end), new: new_start..new_start + to_u32(put) });
            taken += end - start;
            moved_by += put as i64 - (end - start) as i64;
        }
        let put = scratch.draws.len();
        let len = usize::try_from(draws.len() as i64 + moved_by).expect("no more taken out than listed");
        if len > limits.draws {
            return Err(DrawListRebuild::Limit);
        }
        if (taken + put) * PATCH_SHARE > draws.len() {
            return Err(DrawListRebuild::Share);
        }
        let Scratch {
            draws: fresh_draws,
            commands: fresh_commands,
            deformed: fresh_deformed,
            cullable: fresh_cullable,
            cut_draws: fresh_cut_draws,
            spans,
            marked,
            characters,
            took,
            tail_draws,
            tail_commands,
            tail_deformed,
            tail_cullable,
        } = scratch;
        *took = taken > 0;
        for variant in
            SurfaceVariant::ALL.into_iter().filter(|variant| matches!(variant.shading, Shading::Character(_)))
        {
            let index = variant.index();
            let fresh =
                fresh_commands.iter().flat_map(|format| &format[index]).map(|command| command.material);
            characters.extend(fresh.chain(fresh_deformed[index].iter().map(|draw| draw.material)));
        }
        let from = spans[0].old.start;
        if taken + put == 0 {
            return Ok(from..from);
        }
        let moved = spans.iter().any(|span| span.old.len() != span.new.len());
        let written = from..if moved { to_u32(len) } else { spans[spans.len() - 1].new.end };
        if marked.len() < slots.len() {
            marked.resize(slots.len(), false);
        }
        for &slot in changed {
            marked[slot as usize] = true;
        }

        // The records, in slot order: what lies between the changed instances' kept, theirs put in its place.
        tail_draws.clear();
        tail_draws.extend(draws.drain(from as usize..));
        let (mut at, mut put) = (from, 0);
        for span in spans.iter() {
            draws.extend_from_slice(&tail_draws[(at - from) as usize..(span.old.start - from) as usize]);
            draws.extend_from_slice(&fresh_draws[put..put + span.new.len()]);
            (at, put) = (span.old.end, put + span.new.len());
        }
        draws.extend_from_slice(&tail_draws[(at - from) as usize..]);

        // Each group merged, and the sorted ones' orders following.
        let merge = Merge { spans, marked, from, moved };
        let layers = SurfaceVariant::EYE_LAYERS.index();
        for (format, (commands, fresh)) in commands.iter_mut().zip(fresh_commands).enumerate() {
            for (variant, (commands, fresh)) in commands.iter_mut().zip(fresh).enumerate() {
                let touched = if variant == layers {
                    merge.layers(commands, fresh, &layer)
                } else {
                    merge.group(commands, fresh, tail_commands)
                };
                let Some(&variant) = SurfaceVariant::DEPTH_WRITING.get(variant) else { continue };
                if touched {
                    orders.build_group(format, variant, commands);
                } else if moved {
                    orders.renumber_ranks(format, variant, |record| renumber(spans, record));
                }
            }
        }
        for (variant, (deformed, fresh)) in deformed.iter_mut().zip(fresh_deformed).enumerate() {
            if variant == layers {
                merge.layers(deformed, fresh, &layer);
            } else {
                merge.group(deformed, fresh, tail_deformed);
            }
        }

        // The cull candidates, in slot order, with the counts they carry.
        let first = cullable.partition_point(|candidate| candidate.slot < changed[0]);
        tail_cullable.clear();
        tail_cullable.extend(cullable.drain(first..).zip(cut_draws.drain(first..)));
        *foliage_instances += to_u32(fresh_cullable.iter().filter(|candidate| candidate.foliage).count());
        *faded += fresh_cut_draws.iter().sum::<u32>();
        let mut fresh = fresh_cullable.drain(..).zip(fresh_cut_draws.drain(..)).peekable();
        for (candidate, cut) in tail_cullable.drain(..) {
            if marked[candidate.slot as usize] {
                *foliage_instances -= u32::from(candidate.foliage);
                *faded -= cut;
                continue;
            }
            for (new, new_cut) in iter::from_fn(|| fresh.next_if(|(new, _)| new.slot < candidate.slot)) {
                cullable.push(new);
                cut_draws.push(new_cut);
            }
            cullable.push(candidate);
            cut_draws.push(cut);
        }
        for (new, cut) in fresh {
            cullable.push(new);
            cut_draws.push(cut);
        }
        for &slot in changed {
            marked[slot as usize] = false;
        }
        Ok(written)
    }
}

impl DrawList {
    /// What the last [`Self::patch`] that held put in: the materials of its fresh records in the anime character
    /// family's variants, and whether it took any record out. Meaningful only after a patch.
    pub(crate) fn patched_characters(&self) -> (&[MaterialHandle], bool) {
        (&self.scratch.characters, self.scratch.took)
    }
}

#[cfg(test)]
mod tests;
