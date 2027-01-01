//! The persistent GPU scene (spec §5.12 "Scene and draws"): each mesh instance keeps one slot
//! of the instance buffer from the packet that adds it until the packet that removes it.
//!
//! - [`InstanceSlots`] maps stable [`InstanceId`]s to slots, reusing freed slots through a free
//!   list, and keeps a CPU mirror of the instance buffer. Applying a packet's deltas rewrites
//!   only the slots they touch and marks those for upload. It also lists the slots whose mesh
//!   changed or that were freed, for the per-instance skinning state that follows them.
//! - Each slot keeps the transform it was last drawn with, for velocity (M1 R2): a moved
//!   instance is uploaded with both, and once more when it comes to rest.
//! - [`DrawList`] turns the live slots into draw records and draw commands. Draws name their
//!   instance by slot, so a transform change leaves them as they are: the list changes only
//!   when instances are added or removed, change mesh, or start or stop fading (M1 C7: a fading
//!   instance's opaque anime character draws go through the alpha-tested variants, which can
//!   discard; see the `characters` module), which patch it in place (M6 J6b, the `patch`
//!   module), or when a material changes permutation or meshes move in the pool, which rebuild it
//!   whole ([`ListChanges`], [`DrawListRebuild`]).
//! - [`GpuScene`] owns both, plus the instance and draw-record buffers. `prepare` applies a
//!   packet and sizes the instance buffer, and `build_draws`, once the frame's characters have
//!   given each slot its fade, patches or rebuilds the draw list if something it follows changed;
//!   the frame's uploads pass then writes the dirty slots, in contiguous runs, and the draw records
//!   that changed ([`Unsent`]: all of them after a rebuild), through the staging belt.
//! - Both buffers stay within their device limits (review RA-004): slots past the instance
//!   buffer's are neither uploaded nor drawn, and the draw list takes whole instances, in slot
//!   order, while their draws fit the records' ([`DrawLimits`]).
//!
//! The commands are for the portable CPU-driven submission path. Mesh vertices are selected by
//! buffer offset, draw records by first instance where supported and by buffer offset elsewhere
//! (see the crate docs).
//!
//! Draws of static meshes are grouped by position format, whose pipelines and stream slab
//! differ, and within a format by surface variant ([`SurfaceVariant`]: the material's family and
//! its static permutation), each its own pipeline, so draws sort by pipeline (§5.12) whatever
//! order their instances and submeshes come in, and families mix freely within a mesh; within a
//! group they come in slot order, except that an eye's layers (M1 C6) come in their layers'
//! order, each over the ones before it. Draws of skinned or morphed meshes form groups of their own,
//! per variant: each instance draws from its own skinning outputs (f32 positions), so they bind
//! by instance slot rather than by mesh. Each draw record carries its mesh's dequantization, so
//! the vertex shaders decode any mesh without another binding. Each view compacts a list of its
//! own every frame (M5 D1, the `draw::lists` module): the shadow views draw a group's
//! depth-writing static surfaces by mesh, and the views that write colour the world's by mesh and
//! material (M5 D2), in orders sorted when the list is rebuilt (so a frame that only moves
//! instances sorts nothing); the anime characters' surfaces keep this order there.
//! Sorting transparent draws back to front depends on where things are, so it will run every
//! frame that has them.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::ops::Range;
use std::time::Duration;

use bytemuck::Zeroable;
use glam::{Mat4, Vec3};
use sapphire_assets::material::{MaterialFamily, MaterialFlags};
use sapphire_rhi::wgpu;

use crate::bounds::{Sphere, max_stretch};
use crate::buffer::{self, GrowableBuffer};
use crate::draw::Orders;
use crate::gpu_types::{DrawData, InstanceData};
use crate::materials::MaterialHandle;
use crate::mesh_pool::{MeshRecord, MeshStreams};
use crate::near::Reach;
use crate::pipelines::{Coverage, Shading, SurfaceVariant, format_index, mesh_draw};
use crate::view_cull::CullCandidate;
use crate::{CasterReach, CellPart, InstanceDeltas, InstanceId, MeshHandle};

mod patch;

const INSTANCE_BYTES: u64 = size_of::<InstanceData>() as u64;
const DRAW_BYTES: u64 = size_of::<DrawData>() as u64;

/// The instance and draw-record buffers and the CPU state they mirror.
#[derive(Debug)]
pub(crate) struct GpuScene {
    slots: InstanceSlots,
    draw_list: DrawList,
    instances: GrowableBuffer,
    /// Draw records, read as instance-step vertex data (vertex slot 0).
    draws: GrowableBuffer,
    /// What the draw list must follow since it was built (M6 J6b).
    changes: ListChanges,
    /// The records `draws` doesn't hold as the list does, for the next frame's uploads pass (M6 J6b).
    unsent: Unsent,
    /// The last packet applied, to check none is skipped.
    last_frame: Option<u64>,
    /// Instances the last packet added or changed.
    changed: u32,
    /// Draw list builds since creation, whole or patched, and of those the patched (M6 J6b).
    builds: u32,
    patches: u32,
    /// How the last `build_draws` left the list, and the records it wrote (M6 J6b): kept, none.
    last_build: (DrawListChange, u32),
    /// What the last `build_draws` took on the CPU (M6 J6): zero when it kept the list.
    build_time: Duration,
    /// Live instances in slots past the instance buffer's limit, which don't draw.
    instances_over_limit: u32,
    /// An instance or a draw past its buffer's limit was logged: each is logged once.
    warned: [bool; 2],
    /// The slots that came near the main view's eye, or left, this frame ([`Self::follow_near`]): kept for its
    /// capacity.
    near_changed: Vec<u32>,
}

impl GpuScene {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let limits = device.limits();
        Self {
            slots: InstanceSlots::default(),
            draw_list: DrawList::default(),
            instances: GrowableBuffer::new(
                device,
                "instances",
                wgpu::BufferUsages::STORAGE,
                256 * INSTANCE_BYTES,
                limits.max_storage_buffer_binding_size.min(limits.max_buffer_size),
            ),
            draws: GrowableBuffer::new(
                device,
                "draw records",
                wgpu::BufferUsages::VERTEX,
                1024 * DRAW_BYTES,
                limits.max_buffer_size,
            ),
            changes: ListChanges::default(),
            unsent: Unsent::default(),
            last_frame: None,
            changed: 0,
            builds: 0,
            patches: 0,
            last_build: (DrawListChange::Kept, 0),
            build_time: Duration::ZERO,
            instances_over_limit: 0,
            warned: [false; 2],
            near_changed: Vec::new(),
        }
    }

    /// The slots the instance buffer can hold: instances in later slots don't draw.
    fn slot_limit(&self) -> u32 {
        u32::try_from(self.instances.max_items(INSTANCE_BYTES)).unwrap_or(u32::MAX)
    }

    /// Applies packet `frame`'s instance deltas, marking the draw list stale if the drawn set
    /// changed, and makes room in the instance buffer. Returns `true` when the instance buffer
    /// was replaced, so bind groups that reference it must be rebuilt. [`Self::build_draws`]
    /// follows, once the frame's characters have given their instances their fades.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: u64,
        deltas: &InstanceDeltas,
    ) -> bool {
        profiling::scope!("GpuScene::prepare");
        debug_assert!(
            self.last_frame.is_none_or(|last| frame == last + 1),
            "packet {frame} after packet {:?}: every packet must be prepared, in order, or its deltas are lost",
            self.last_frame
        );
        self.last_frame = Some(frame);
        self.changed = to_u32(deltas.changed.len());
        if self.slots.apply(deltas) {
            self.changes.slots_changed(&self.slots);
        }
        // Slots past the buffer's limit (a storage binding: 699 050 instances on the device floor)
        // are neither uploaded nor drawn (review RA-004), so the buffer never needs more.
        let limit = self.slot_limit();
        self.instances_over_limit = to_u32(self.slots.live_past(limit));
        if self.instances_over_limit > 0 && !std::mem::replace(&mut self.warned[0], true) {
            tracing::warn!(
                target: crate::LOG_TARGET,
                instances = self.instances_over_limit,
                limit,
                "the instance buffer is full: instances past its limit don't draw"
            );
        }
        let held = (self.slots.len() as u64).min(u64::from(limit));
        // The old buffer holds every slot uploaded so far: a GPU copy keeps them all without
        // sending them again.
        let uploaded = self.instances.buffer().size();
        self.instances.reserve(device, queue, held * INSTANCE_BYTES, uploaded)
    }

    /// Brings the draw list up to date if the drawn set changed since it was built, and makes room for its
    /// records: patched in place where `patch` (`RenderSettings::patch_draw_list`, M6 J6b) and the change allow,
    /// else rebuilt whole (the `patch` module). `material` gives a material's family, flags and eye layer
    /// (`DrawList::build`'s `material_kind` and `layer`). Returns whether it changed. A build is timed whole, the list
    /// and its records' room ([`Self::build_time`], M6 J6); a frame that keeps the list reads no clock.
    pub(crate) fn build_draws(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &[MeshRecord],
        material: impl Fn(MaterialHandle) -> (MaterialFamily, MaterialFlags, u32),
        patch: bool,
    ) -> bool {
        (self.last_build, self.build_time) = ((DrawListChange::Kept, 0), Duration::ZERO);
        if !self.changes.stale {
            return false;
        }
        profiling::scope!("GpuScene::build_draws");
        let stopwatch = sapphire_time::Stopwatch::start();
        let material_kind = |handle| {
            let (family, flags, _) = material(handle);
            (family, flags)
        };
        let max_draws = usize::try_from(self.draws.max_items(DRAW_BYTES)).unwrap_or(usize::MAX);
        let limits = DrawLimits { slots: self.slot_limit(), draws: max_draws };
        let layer = |handle| material(handle).2;
        let list = &mut self.draw_list;
        let Some((change, written)) =
            self.changes.follow(list, meshes, material_kind, layer, &self.slots, limits, patch)
        else {
            return false;
        };
        if self.draw_list.over_limit > 0 && !std::mem::replace(&mut self.warned[1], true) {
            tracing::warn!(
                target: crate::LOG_TARGET,
                draws = self.draw_list.over_limit,
                limit = max_draws,
                "the draw records are full: instances whose draws pass their limit don't draw"
            );
        }
        // The records the build wrote join those still to send; a grown buffer keeps those before them, which the
        // GPU holds already (after a rebuild, none). They fit: the list holds no more than the limit.
        let len = to_u32(self.draw_list.draws.len());
        let records = &mut self.draws;
        self.unsent.built(written.clone(), len, |kept| {
            records.reserve(device, queue, u64::from(len) * DRAW_BYTES, u64::from(kept) * DRAW_BYTES)
        });
        self.builds += 1;
        self.patches += u32::from(change == DrawListChange::Patched);
        self.last_build = (change, written.end - written.start);
        self.build_time = stopwatch.elapsed();
        true
    }

    /// A frame that prepares nothing of the world's (a held frame, M6 F7) keeps the list: its build time and how it
    /// left the list are none, not the last build's.
    pub(crate) fn keep_draws(&mut self) {
        (self.last_build, self.build_time) = ((DrawListChange::Kept, 0), Duration::ZERO);
    }

    /// What the last [`Self::build_draws`] took on the CPU: the list built, whole or patched, and room for its
    /// records, whose bytes the frame's uploads pass writes as it records; zero on a frame that kept the list.
    pub(crate) fn build_time(&self) -> Duration {
        self.build_time
    }

    /// How the last [`Self::build_draws`] left the draw list (M6 J6b), and the records it wrote for upload: the
    /// whole list after a rebuild, from the first change on after a patch, none when it kept the list.
    pub(crate) fn last_build(&self) -> (DrawListChange, u32) {
        self.last_build
    }

    /// Meshes were moved in the pool: rebuild the draw list whole on the next `build_draws`.
    pub(crate) fn meshes_moved(&mut self) {
        self.changes.rebuild_whole(DrawListRebuild::PoolMoved);
    }

    /// A material changed its surface variant, eye layer or reflection: rebuild the draw list whole on the next
    /// `build_draws`.
    pub(crate) fn materials_changed(&mut self) {
        self.changes.rebuild_whole(DrawListRebuild::Material);
    }

    /// The instances in `slots` started or stopped fading or dissolving, or being near the eye, so their records move
    /// between variants (M1 C7): the draw list patches them where `patch` (M6 J6b), and rebuilds whole on the arm
    /// that never patches, as before J6b.
    pub(crate) fn cuts_changed(&mut self, slots: &[u32], patch: bool) {
        if slots.is_empty() {
            return;
        }
        if patch {
            self.changes.slots_cut(slots, self.slots.len());
        } else {
            self.changes.rebuild_whole(DrawListRebuild::Arm);
        }
    }

    /// Follows the instances that are near the main view's eye, within `reach` ([`InstanceSlots::follow_near`]), and
    /// has the draw list take those that came or went, as [`Self::cuts_changed`]'s. Allocates nothing once
    /// it has held as many as come and go in a frame.
    pub(crate) fn follow_near(&mut self, reach: Option<Reach>, meshes: &[MeshRecord], patch: bool) {
        let mut changed = std::mem::take(&mut self.near_changed);
        self.slots.follow_near(reach, meshes, &mut changed);
        self.cuts_changed(&changed, patch);
        self.near_changed = changed;
    }

    /// A mesh was uploaded: the list holds none of its draws until a packet gives an instance its handle, which the
    /// slots list, so a patch has nothing to follow; the path before M6 J6b rebuilt the list for it.
    pub(crate) fn mesh_uploaded(&mut self) {
        self.changes.mesh_seen();
    }

    /// Mesh `mesh` was replaced in place (hot reload, live link): the next `prepare` lists its
    /// instances as given a mesh again, so what follows meshes (skinning outputs) starts over, and
    /// the draw list follows them.
    pub(crate) fn mesh_replaced(&mut self, mesh: MeshHandle) {
        self.slots.remesh(mesh);
        self.changes.mesh_seen();
    }

    pub(crate) fn instance_buffer(&self) -> &wgpu::Buffer {
        self.instances.buffer()
    }

    /// The instances by slot, as the last `prepare` left them.
    pub(crate) fn slots(&self) -> &InstanceSlots {
        &self.slots
    }

    /// The instances by slot, to point them at their character entries after `prepare`.
    pub(crate) fn slots_mut(&mut self) -> &mut InstanceSlots {
        &mut self.slots
    }

    /// Splits the scene between a frame's passes: the uploads pass writes what changed, and
    /// the draw passes read the draw list and its record buffer.
    pub(crate) fn split_for_record(&mut self) -> (SceneUpload<'_>, &DrawList, &GrowableBuffer) {
        let limit = self.slot_limit();
        let Self { slots, draw_list, instances, draws, unsent, .. } = self;
        let upload = SceneUpload {
            slots,
            limit,
            instances: instances.buffer(),
            draw_records: (&draw_list.draws, draws.buffer()),
            unsent,
        };
        (upload, draw_list, draws)
    }

    /// Instances drawn.
    pub(crate) fn live_instances(&self) -> u32 {
        to_u32(self.slots.live_count())
    }

    /// Live instances in slots past the instance buffer's limit after the last `prepare`: they
    /// don't draw.
    pub(crate) fn instances_over_limit(&self) -> u32 {
        self.instances_over_limit
    }

    /// Surface draws, per [`SurfaceVariant::ALL`] entry.
    pub(crate) fn draw_counts(&self) -> [u32; SurfaceVariant::ALL.len()] {
        SurfaceVariant::ALL.map(|variant| to_u32(self.draw_list.len(variant)))
    }

    /// The draws of the live instances, as the last `prepare` left them.
    pub(crate) fn draw_list(&self) -> &DrawList {
        &self.draw_list
    }

    /// Instances the last packet added or changed.
    pub(crate) fn changed_instances(&self) -> u32 {
        self.changed
    }

    /// Draw list builds since creation, whole or patched (M6 J6b).
    pub(crate) fn draw_list_builds(&self) -> u32 {
        self.builds
    }

    /// Of [`Self::draw_list_builds`], those that patched the list (M6 J6b).
    pub(crate) fn draw_list_patches(&self) -> u32 {
        self.patches
    }

    /// Times either buffer grew.
    pub(crate) fn growths(&self) -> buffer::GrowthStats {
        self.instances.growths() + self.draws.growths()
    }

    /// New buffers that hold at most `instances` instances and `draws` draw records, for tests
    /// of full ones. Before the first instance is added.
    #[cfg(test)]
    pub(crate) fn limit(&mut self, device: &wgpu::Device, instances: u64, draws: u64) {
        assert_eq!(self.slots.len(), 0, "limit the scene before adding instances");
        self.instances = self.instances.limited(device, 256 * INSTANCE_BYTES, instances * INSTANCE_BYTES);
        self.draws = self.draws.limited(device, 1024 * DRAW_BYTES, draws * DRAW_BYTES);
    }
}

/// The scene's share of a frame's uploads pass.
pub(crate) struct SceneUpload<'a> {
    slots: &'a mut InstanceSlots,
    /// The slots the instance buffer holds.
    limit: u32,
    instances: &'a wgpu::Buffer,
    draw_records: (&'a [DrawData], &'a wgpu::Buffer),
    unsent: &'a mut Unsent,
}

impl SceneUpload<'_> {
    /// Writes the dirty slots the instance buffer holds and the draw records it doesn't hold yet (after a
    /// rebuild, all of them) through `belt`.
    pub(crate) fn write(self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        let Self { slots, limit, instances, draw_records: (records, record_buffer), unsent } = self;
        slots.flush(limit, |first, data| {
            buffer::stage(
                belt,
                encoder,
                instances,
                u64::from(first) * INSTANCE_BYTES,
                bytemuck::cast_slice(data),
            );
        });
        if let Some(written) = unsent.take(to_u32(records.len())) {
            let (offset, records) = (
                u64::from(written.start) * DRAW_BYTES,
                &records[written.start as usize..written.end as usize],
            );
            buffer::stage(belt, encoder, record_buffer, offset, bytemuck::cast_slice(records));
        }
    }
}

/// How a frame's `prepare` left the scene's draw list (M6 J6b): what the bench's `draw list` rows tell apart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawListChange {
    /// Nothing it follows changed: the frame draws the list as it was.
    #[default]
    Kept,
    /// Instances were added, removed or given another mesh, and the list was patched in place for them.
    Patched,
    /// The list was rebuilt whole: a change a patch doesn't follow, or the arm that never patches.
    Rebuilt(DrawListRebuild),
}

/// Why a frame rebuilt the draw list whole rather than patching it (M6 J6b): what the bench's trace tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawListRebuild {
    /// The list was empty: a load's first list.
    First,
    /// The changes take out and put in more than a patch takes (a quarter of the records, `patch::PATCH_SHARE`).
    Share,
    /// The list is at its limits: draws left out, a changed instance past the instance buffer, or more records
    /// than it holds.
    Limit,
    /// Meshes were moved in the pool (a compaction).
    PoolMoved,
    /// A material changed its surface variant, eye layer or reflection.
    Material,
    /// Frames held (M6 F7) gathered more changes than there are slots.
    Held,
    /// The arm that never patches (`RenderSettings::patch_draw_list` off).
    Arm,
}

impl DrawListRebuild {
    /// Its name in the bench's trace.
    pub fn name(self) -> &'static str {
        match self {
            Self::First => "first",
            Self::Share => "share",
            Self::Limit => "limit",
            Self::PoolMoved => "pool",
            Self::Material => "material",
            Self::Held => "held",
            Self::Arm => "arm",
        }
    }
}

/// What the draw list must follow since it was built (M6 J6b, the `patch` module).
#[derive(Debug, Default)]
pub(crate) struct ListChanges {
    /// Something it follows changed: the path before J6b rebuilds on this alone.
    stale: bool,
    /// What changed needs the list rebuilt whole, and why (the first such change).
    whole: Option<DrawListRebuild>,
    /// The slots each `InstanceSlots::apply` since it was built freed or gave a mesh, in no order, maybe more
    /// than once: a held frame (M6 F7) applies its packet and builds nothing.
    slots: Vec<u32>,
}

impl ListChanges {
    /// The last [`InstanceSlots::apply`] changed the drawn set: its freed and meshed slots join the changes, unless
    /// they outnumber the slots, when the list is rebuilt whole instead (frames held for long).
    pub(crate) fn slots_changed(&mut self, slots: &InstanceSlots) {
        self.stale = true;
        if self.whole.is_some() {
            return;
        }
        self.slots.extend_from_slice(slots.freed());
        self.slots.extend_from_slice(slots.meshed());
        if self.slots.len() > slots.len() {
            self.rebuild_whole(DrawListRebuild::Held);
        }
    }

    /// The instances in `cut` started or stopped fading or dissolving: they join the changes, as
    /// [`Self::slots_changed`]'s do, of a list of `slots` slots.
    pub(crate) fn slots_cut(&mut self, cut: &[u32], slots: usize) {
        self.stale = true;
        if self.whole.is_some() {
            return;
        }
        self.slots.extend_from_slice(cut);
        if self.slots.len() > slots {
            self.rebuild_whole(DrawListRebuild::Held);
        }
    }

    /// Something every record may follow changed: the next build is whole, for `why` unless something before it
    /// already made it so.
    pub(crate) fn rebuild_whole(&mut self, why: DrawListRebuild) {
        self.stale = true;
        self.whole.get_or_insert(why);
        self.slots.clear();
    }

    /// A mesh was uploaded or replaced in place: what the list follows of it, the slots list (an instance given
    /// it, or each of its instances at the next `apply`), but the path before J6b rebuilt for it alone.
    pub(crate) fn mesh_seen(&mut self) {
        self.stale = true;
    }

    /// Brings `list` up to date with what changed, from the live `slots`, as [`DrawList::build`] takes its
    /// arguments: patched where `patch` allows and the change can be ([`DrawList::patch`]), else rebuilt whole.
    /// Returns how, and the records it wrote; `None` when the list stands as it is, nothing listed having changed
    /// (always so where nothing changed, and where only meshes were seen on the patching arm).
    #[expect(clippy::too_many_arguments, reason = "the build's own arguments, and the arm")]
    pub(crate) fn follow(
        &mut self,
        list: &mut DrawList,
        meshes: &[MeshRecord],
        material_kind: impl Fn(MaterialHandle) -> (MaterialFamily, MaterialFlags),
        layer: impl Fn(MaterialHandle) -> u32,
        slots: &InstanceSlots,
        limits: DrawLimits,
        patch: bool,
    ) -> Option<(DrawListChange, Range<u32>)> {
        if !std::mem::take(&mut self.stale) {
            return None;
        }
        let whole = self.whole.take().or((!patch).then_some(DrawListRebuild::Arm));
        let patched = match whole {
            Some(why) => Err(why),
            None => {
                self.slots.sort_unstable();
                self.slots.dedup();
                if self.slots.is_empty() {
                    return None;
                }
                list.patch(meshes, &material_kind, &layer, slots, limits, &self.slots)
            }
        };
        self.slots.clear();
        Some(match patched {
            Ok(written) => (DrawListChange::Patched, written),
            Err(why) => {
                list.build(meshes, material_kind, layer, slots, limits);
                (DrawListChange::Rebuilt(why), 0..to_u32(list.draws.len()))
            }
        })
    }
}

/// The draw records the GPU's buffer doesn't hold as the list does (M6 J6b): one range, from the first record a
/// build wrote since the last upload to the last, which the next frame's uploads pass writes. A lost frame's stay
/// until a frame that runs.
#[derive(Debug, Default)]
pub(crate) struct Unsent(Option<Range<u32>>);

impl Unsent {
    /// `records` changed and join what's unsent.
    pub(crate) fn add(&mut self, records: Range<u32>) {
        if records.is_empty() {
            return;
        }
        self.0 = Some(match self.0.take() {
            Some(unsent) => unsent.start.min(records.start)..unsent.end.max(records.end),
            None => records,
        });
    }

    /// A build wrote `written` of a list of `len` records: they join what's unsent. `reserve` makes room for the
    /// list, keeping the records it's given (those before the first unsent, which the buffer holds as the list
    /// does; after a rebuild, none), and says whether it made a new buffer, which holds only those.
    pub(crate) fn built(&mut self, written: Range<u32>, len: u32, reserve: impl FnOnce(u32) -> bool) {
        self.add(written);
        let kept = self.0.as_ref().map_or(len, |unsent| unsent.start.min(len));
        if reserve(kept) {
            self.add(kept..len);
        }
    }

    /// The records to write, of a list of `len`, which then count as sent.
    pub(crate) fn take(&mut self, len: u32) -> Option<Range<u32>> {
        self.0.take().map(|unsent| unsent.start.min(len)..unsent.end.min(len))
    }
}

/// Instances in slots keyed by stable ID, with a free list, and the CPU mirror of their GPU
/// data.
#[derive(Debug, Default)]
pub(crate) struct InstanceSlots {
    /// Per slot: what the instance buffer holds there (stale for free slots).
    data: Vec<InstanceData>,
    /// Per slot.
    slots: Vec<Slot>,
    /// Slots no instance uses, reused most recently freed first.
    free: Vec<u32>,
    ids: HashMap<InstanceId, u32, BuildHasherDefault<IdHasher>>,
    /// Slots written since the last flush, each listed once.
    dirty: Vec<u32>,
    /// Slots the last `apply` freed, then slots it gave a mesh: new instances, mesh changes and
    /// instances of meshes replaced in place. A slot freed and reused within one packet is in
    /// both.
    freed: Vec<u32>,
    meshed: Vec<u32>,
    /// Meshes replaced in place since the last `apply`.
    remeshed: Vec<MeshHandle>,
    /// Slots whose [`Slot::posed`] changed since the last `apply`.
    reposed: Vec<u32>,
    /// How many slots are [`Slot::near`].
    near: u32,
}

#[derive(Clone, Copy, Debug)]
struct Slot {
    /// The IDs live in [`InstanceSlots::ids`]. A walk in slot order needs only occupancy.
    live: bool,
    /// [`max_stretch`] of the current transform. Shared by the views, shadows and mip estimate.
    stretch: f32,
    mesh: MeshHandle,
    /// Listed in `InstanceSlots::dirty`.
    dirty: bool,
    /// Its pose's object-space bounds, where they aren't its mesh's cooked ones (M2 N4; the `bounds`
    /// module).
    posed: Option<Sphere>,
    /// The zone cell it draws as part of (M6 J7b, [`InstanceDeltas::cells`]).
    cell: Option<CellPart>,
    /// Which of the sun's cascades it casts into (M6 H5, [`InstanceDeltas::reaches`]).
    reach: CasterReach,
    /// It is near the main view's eye, which fades what is ([`InstanceSlots::follow_near`]).
    near: bool,
}

impl InstanceSlots {
    /// Applies removals, then additions and changes. Returns `true` when the set of drawn
    /// meshes changed (an instance was added or removed, or changed mesh), which invalidates
    /// the draw list. A transform change only marks its slot for upload.
    pub(crate) fn apply(&mut self, deltas: &InstanceDeltas) -> bool {
        let mut drawn_changed = false;
        self.freed.clear();
        self.meshed.clear();
        self.reposed.clear();
        for id in &deltas.removed {
            if let Some(slot) = self.ids.remove(id) {
                self.slots[slot as usize].live = false;
                self.free.push(slot);
                self.freed.push(slot);
                drawn_changed = true;
            }
        }
        if !self.remeshed.is_empty() {
            for (index, slot) in self.slots.iter_mut().enumerate() {
                if slot.live && self.remeshed.contains(&slot.mesh) {
                    self.meshed.push(to_u32(index));
                    slot.posed = None;
                }
            }
            self.remeshed.clear();
            drawn_changed = true;
        }
        let remeshed = self.meshed.len();
        for instance in &deltas.changed {
            let slot = match self.ids.get(&instance.id) {
                Some(&slot) => {
                    let entry = &mut self.slots[slot as usize];
                    if entry.mesh != instance.mesh {
                        entry.mesh = instance.mesh;
                        entry.posed = None;
                        self.meshed.push(slot);
                        drawn_changed = true;
                    }
                    self.data[slot as usize].set_transform(instance.transform);
                    slot
                }
                None => {
                    let slot = self.allocate(instance.mesh);
                    self.ids.insert(instance.id, slot);
                    self.meshed.push(slot);
                    drawn_changed = true;
                    // A new instance has no motion to draw.
                    self.data[slot as usize] = InstanceData::new(instance.transform);
                    slot
                }
            };
            let entry = &mut self.slots[slot as usize];
            entry.stretch = max_stretch(instance.transform);
            if !entry.dirty {
                entry.dirty = true;
                self.dirty.push(slot);
            }
        }
        if remeshed > 0 && self.meshed.len() > remeshed {
            // A mesh replacement and a redirect in the same packet may name the same slot.
            // Both the patch budget and the skinning reset count distinct changes.
            self.meshed.sort_unstable();
            self.meshed.dedup();
        }
        for (id, part) in &deltas.cells {
            if let Some(&slot) = self.ids.get(id) {
                self.slots[slot as usize].cell = Some(*part);
            }
        }
        for (id, reach) in &deltas.reaches {
            if let Some(&slot) = self.ids.get(id) {
                self.slots[slot as usize].reach = *reach;
            }
        }
        for id in &deltas.unfading {
            if let Some(&slot) = self.ids.get(id) {
                self.data[slot as usize].unfading = 1;
                let entry = &mut self.slots[slot as usize];
                if !entry.dirty {
                    entry.dirty = true;
                    self.dirty.push(slot);
                }
            }
        }
        drawn_changed
    }

    /// Which of the sun's cascades the live instance in `slot` casts into (M6 H5); [`CasterReach::Every`] for a
    /// free slot.
    pub(crate) fn reach(&self, slot: u32) -> CasterReach {
        self.slots
            .get(slot as usize)
            .filter(|entry| entry.live)
            .map_or(CasterReach::Every, |entry| entry.reach)
    }

    /// The zone cell the live instance in `slot` draws as part of (M6 J7b), if any.
    pub(crate) fn cell(&self, slot: u32) -> Option<CellPart> {
        self.slots.get(slot as usize).filter(|entry| entry.live).and_then(|entry| entry.cell)
    }

    /// Points the live instance in `slot` at entry `index` of the frame's character buffer (0,
    /// the world's key light, for none), marking it for upload if that changed. Free slots are
    /// left alone.
    pub(crate) fn set_character(&mut self, slot: u32, index: u32) {
        let Some(entry) = self.slots.get_mut(slot as usize).filter(|entry| entry.live) else {
            return;
        };
        let data = &mut self.data[slot as usize];
        if data.character != index {
            data.character = index;
            if !entry.dirty {
                entry.dirty = true;
                self.dirty.push(slot);
            }
        }
    }

    /// The character entry the instance in `slot` reads.
    #[cfg(test)]
    pub(crate) fn character(&self, slot: u32) -> u32 {
        self.data[slot as usize].character
    }

    /// Gives the live instance in `slot` its character's fade (M1 C7) and dissolve (M5 L11), 0
    /// each drawn whole, marking it for upload if they changed. Returns whether it started or
    /// stopped being cut ([`Self::cut`]), which moves its opaque draws between variants. Free
    /// slots are left alone.
    pub(crate) fn set_cut(&mut self, slot: u32, fade: f32, dissolve: f32) -> bool {
        let Some(entry) = self.slots.get_mut(slot as usize).filter(|entry| entry.live) else {
            return false;
        };
        let data = &mut self.data[slot as usize];
        if data.fade == fade && data.dissolve == dissolve {
            return false;
        }
        let flipped = is_cut(data) != (fade > 0.0 || dissolve > 0.0);
        (data.fade, data.dissolve) = (fade, dissolve);
        if !entry.dirty {
            entry.dirty = true;
            self.dirty.push(slot);
        }
        flipped
    }

    /// Whether the instance in `slot` is cut: its character fades (M1 C7) or dissolves (M5 L11),
    /// so its opaque anime character draws go through the alpha-tested variants.
    pub(crate) fn cut(&self, slot: u32) -> bool {
        self.data.get(slot as usize).is_some_and(is_cut)
    }

    /// Finds the instances whose box comes within `reach` of the main view's eye (the `near` module), none without one,
    /// and lists those that came or went in `changed`. An instance that never fades is never near.
    pub(crate) fn follow_near(
        &mut self,
        reach: Option<Reach>,
        meshes: &[MeshRecord],
        changed: &mut Vec<u32>,
    ) {
        changed.clear();
        if reach.is_none() && self.near == 0 {
            return;
        }
        profiling::scope!("InstanceSlots::follow_near");
        let mut count = 0;
        for (slot, (entry, data)) in self.slots.iter_mut().zip(&self.data).enumerate() {
            let near = entry.live
                && data.unfading == 0
                && reach.is_some_and(|reach| {
                    let reach = if entry.near { reach.kept() } else { reach };
                    meshes.get(entry.mesh.index()).is_some_and(|record| {
                        let transform = Mat4::from_cols_array_2d(&data.world_from_object);
                        let bounds = entry.posed.unwrap_or(record.bounds);
                        let sphere = bounds.transformed_with_stretch(transform, entry.stretch);
                        // A pose's bounds are its sphere alone.
                        let half = entry.posed.map_or(record.half, |posed| Vec3::splat(posed.radius));
                        reach.meets_sphere(sphere.center, sphere.radius)
                            && reach.meets_box(transform, bounds.center, half)
                    })
                });
            count += u32::from(near);
            if near != entry.near {
                entry.near = near;
                changed.push(to_u32(slot));
            }
        }
        self.near = count;
    }

    /// Whether the live instance in `slot` is near the eye ([`Self::follow_near`]), so its opaque environment draws go
    /// through [`SurfaceVariant::NEAR`].
    pub(crate) fn near(&self, slot: u32) -> bool {
        self.slots.get(slot as usize).is_some_and(|entry| entry.live && entry.near)
    }

    /// Takes the mesh off each instance the last [`Self::apply`] gave a handle that isn't `current`: one
    /// freed, or another renderer's. It draws nothing, rather than whatever came to hold that index.
    /// Returns how many there were.
    pub(crate) fn disown(&mut self, current: impl Fn(MeshHandle) -> bool) -> usize {
        let mut disowned = 0;
        for &slot in &self.meshed {
            let entry = &mut self.slots[slot as usize];
            if !current(entry.mesh) {
                entry.mesh = MeshHandle::NONE;
                disowned += 1;
            }
        }
        disowned
    }

    /// Lists every live instance of `mesh` as given a mesh by the next [`Self::apply`].
    pub(crate) fn remesh(&mut self, mesh: MeshHandle) {
        if !self.remeshed.contains(&mesh) {
            self.remeshed.push(mesh);
        }
    }

    fn allocate(&mut self, mesh: MeshHandle) -> u32 {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.slots.push(Slot {
                live: false,
                stretch: 1.0,
                mesh,
                dirty: false,
                posed: None,
                cell: None,
                reach: CasterReach::Every,
                near: false,
            });
            self.data.push(InstanceData::zeroed());
            to_u32(self.slots.len() - 1)
        });
        let entry = &mut self.slots[slot as usize];
        entry.live = true;
        entry.mesh = mesh;
        entry.posed = None;
        entry.cell = None;
        entry.reach = CasterReach::Every;
        entry.near = false;
        slot
    }

    /// Slots in use or free: the instance buffer must hold this many.
    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn live_count(&self) -> usize {
        self.ids.len()
    }

    /// Live instances in slot `limit` or later.
    pub(crate) fn live_past(&self, limit: u32) -> usize {
        self.slots.get(limit as usize..).map_or(0, |past| past.iter().filter(|slot| slot.live).count())
    }

    /// The slot of a live instance.
    pub(crate) fn slot(&self, id: InstanceId) -> Option<u32> {
        self.ids.get(&id).copied()
    }

    /// The mesh of the live instance in `slot`.
    pub(crate) fn mesh(&self, slot: u32) -> Option<MeshHandle> {
        self.slots.get(slot as usize).filter(|entry| entry.live).map(|entry| entry.mesh)
    }

    /// Slots the last [`Self::apply`] freed.
    pub(crate) fn freed(&self) -> &[u32] {
        &self.freed
    }

    /// Slots the last [`Self::apply`] gave a mesh, after [`Self::freed`]: added instances and
    /// changed meshes.
    pub(crate) fn meshed(&self) -> &[u32] {
        &self.meshed
    }

    /// Gives the live instance in `slot` its pose's object-space bounds, `None` meaning its mesh's
    /// cooked ones (the `bounds` module), listing it in [`Self::reposed`] if that changed. Free slots
    /// are left alone.
    pub(crate) fn set_posed(&mut self, slot: u32, posed: Option<Sphere>) {
        let Some(entry) = self.slots.get_mut(slot as usize).filter(|entry| entry.live) else {
            return;
        };
        if entry.posed != posed {
            entry.posed = posed;
            self.reposed.push(slot);
        }
    }

    /// The object-space bounds the live instance in `slot` was last posed with, where they aren't
    /// its mesh's cooked ones.
    pub(crate) fn posed(&self, slot: u32) -> Option<Sphere> {
        self.slots.get(slot as usize).filter(|entry| entry.live).and_then(|entry| entry.posed)
    }

    /// Slots whose posed bounds changed since the last [`Self::apply`]: what's chosen by those
    /// bounds and only follows instance changes needs choosing again.
    pub(crate) fn reposed(&self) -> &[u32] {
        &self.reposed
    }

    /// The live instance in `slot`'s bounding sphere in the world: its pose's, or else its mesh's
    /// cooked one, placed by its transform.
    pub(crate) fn world_bounds(&self, slot: u32, meshes: &[MeshRecord]) -> Option<Sphere> {
        let entry = self.slots.get(slot as usize).filter(|entry| entry.live)?;
        let record = meshes.get(entry.mesh.index())?;
        let transform = Mat4::from_cols_array_2d(&self.data[slot as usize].world_from_object);
        Some(entry.posed.unwrap_or(record.bounds).transformed_with_stretch(transform, entry.stretch))
    }

    /// The stretch of [`Self::transform`], or the identity's for a missing instance.
    pub(crate) fn stretch(&self, slot: u32) -> f32 {
        self.slots.get(slot as usize).filter(|entry| entry.live).map_or(1.0, |entry| entry.stretch)
    }

    /// The transform of the live instance in `slot`.
    pub(crate) fn transform(&self, slot: u32) -> Option<Mat4> {
        self.slots
            .get(slot as usize)
            .filter(|entry| entry.live)
            .map(|_| Mat4::from_cols_array_2d(&self.data[slot as usize].world_from_object))
    }

    /// Whether the live instance in `slot` moved since the last frame drawn: its transform isn't the
    /// one it was last drawn with.
    pub(crate) fn moved(&self, slot: u32) -> bool {
        // A clean slot settled at its current transform. Avoid reading two matrices for it.
        self.slots.get(slot as usize).is_some_and(|entry| entry.live && entry.dirty)
            && self.data[slot as usize].previous_world_from_object
                != self.data[slot as usize].world_from_object
    }

    /// Settles every slot as a frame drawn does, writing nothing: for tests of what follows it.
    #[cfg(test)]
    pub(crate) fn settle_drawn(&mut self) {
        self.flush(u32::MAX, |_, _| {});
    }

    /// Live slots with their meshes and transforms, in slot order.
    pub(crate) fn live_transforms(&self) -> impl Iterator<Item = (u32, MeshHandle, Mat4)> + '_ {
        self.live().map(|(slot, mesh)| {
            (slot, mesh, Mat4::from_cols_array_2d(&self.data[slot as usize].world_from_object))
        })
    }

    /// Live slots and their meshes, in slot order.
    pub(crate) fn live(&self) -> impl Iterator<Item = (u32, MeshHandle)> + '_ {
        self.slots
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.live)
            .map(|(index, slot)| (to_u32(index), slot.mesh))
    }

    /// Hands each run of consecutive dirty slots below `limit` to `write` (first slot, data), for
    /// a frame that draws them; slots past it are past the instance buffer's, and don't draw. The
    /// slots then settle: one that moved stays dirty, so the next drawn frame uploads it at rest
    /// (its previous transform equal to its current one) unless it moves again; the others are
    /// marked clean.
    fn flush(&mut self, limit: u32, mut write: impl FnMut(u32, &[InstanceData])) {
        self.dirty.sort_unstable();
        let held = self.dirty.partition_point(|&slot| slot < limit);
        for run in self.dirty[..held].chunk_by(|&a, &b| b == a + 1) {
            let (first, last) = (run[0], run[run.len() - 1]);
            write(first, &self.data[first as usize..=last as usize]);
        }
        let Self { data, slots, dirty, .. } = self;
        dirty.retain(|&slot| {
            let moved = data[slot as usize].settle();
            slots[slot as usize].dirty = moved;
            moved
        });
    }
}

/// Hashes [`InstanceId`]s with one multiply by 2⁶⁴/φ (Fibonacci hashing). The IDs are unique
/// integers, typically entity bits with the index in the low half, so they need mixing into
/// the high bits rather than resistance to chosen collisions; SipHash would cost several times
/// more for every delta.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct IdHasher(u64);

impl Hasher for IdHasher {
    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.write_u64(self.0.rotate_left(8) ^ u64::from(byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = value.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// A static draw on the CPU-driven path. A base vertex or stream offset maps mesh-relative
/// indices to the slab starting at `first_vertex`. Slot 0 supplies record `draw_id` and group 3
/// binds `material`'s resources.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DrawCommand {
    pub indices: Range<u32>,
    pub first_vertex: u32,
    /// The instance's slot: passes that draw some instances and not others (shadows) pick by it.
    pub slot: u32,
    pub draw_id: u32,
    pub material: MaterialHandle,
    /// The instance's mesh, which the draw draws a submesh of: the shadow views' key (the
    /// `draw::lists` module) and what instancing runs are made of (m5-plan D2).
    pub mesh: MeshHandle,
    /// Which of its mesh's level-0 submeshes it draws: [`Self::indices`] are that submesh's at level
    /// 0, and a view that draws the instance at another level draws that level's
    /// (`MeshRecord::lods`, M5 D4, the `levels` module).
    pub submesh: u32,
    /// Bit `l`: the submesh has triangles at level `l` (below `levels::MAX_LEVELS`); a level that
    /// simplified it away draws nothing of it.
    pub levels: u8,
    /// It draws an outline hull too
    /// ([`Permutation::outlined`](crate::pipelines::Permutation::outlined)).
    pub outline: bool,
    /// Its mesh's first element in the pool's foliage buffer (M1 W6), which foliage passes bind
    /// as slot 5; 0 for meshes without a foliage stream, which no foliage pass draws.
    pub foliage: u32,
}

/// A draw of a skinned or morphed instance on the CPU-driven path: positions and shading
/// (slots 1 and 2) come from the skinning outputs of the instance in `slot`, the surface stream
/// (slot 3) from its mesh's sources at word `surface` of the deformable buffer, and group 3 from
/// `material`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DeformedDraw {
    pub indices: Range<u32>,
    pub slot: u32,
    pub surface: u32,
    pub draw_id: u32,
    pub material: MaterialHandle,
    /// The instance's mesh.
    pub mesh: MeshHandle,
    /// Which of its mesh's level-0 submeshes it draws, as [`DrawCommand::submesh`]: a view that
    /// draws the instance at another level draws that level's ranges (M5 D5).
    pub submesh: u32,
    /// Bit `l`: the submesh has triangles at level `l`, as [`DrawCommand::levels`].
    pub levels: u8,
    /// It draws an outline hull too.
    pub outline: bool,
}

/// The draws for every live instance: one per submesh of the mesh's LOD0. Its vectors are
/// reused across rebuilds.
#[derive(Debug)]
pub(crate) struct DrawList {
    pub draws: Vec<DrawData>,
    /// Static meshes, per [`PositionFormat::ALL`](sapphire_assets::mesh::PositionFormat::ALL)
    /// entry, since each format has its own pipelines and slab, then per [`SurfaceVariant::ALL`]
    /// entry.
    pub commands: [[Vec<DrawCommand>; SurfaceVariant::ALL.len()]; 2],
    /// Skinned and morphed meshes, drawn with the f32 pipelines, per [`SurfaceVariant::ALL`]
    /// entry.
    pub deformed: [Vec<DeformedDraw>; SurfaceVariant::ALL.len()],
    /// Instances with at least one foliage draw (M1 W6), for the stats.
    pub foliage_instances: u32,
    /// Anime character draws of fading instances (M1 C7), static and deformed, for the stats:
    /// their opaque ones are drawn through the alpha-tested variants, which the prepasses draw
    /// through their masked pipelines.
    pub faded: u32,
    /// Draws left out because they would pass the draw records' limit ([`DrawLimits`]).
    pub over_limit: u32,
    /// Every instance with draws, in slot order: what each view culls by its bounds (review
    /// RA-O01, M5 D3, the `view_cull` module).
    pub cullable: Vec<CullCandidate>,
    /// The sorted groups' orders (M5 D1), which each view's list is compacted in: built with the
    /// list, so a frame that only moves instances sorts nothing.
    pub orders: Orders,
    /// Per [`Self::cullable`] entry, its draws counted in [`Self::faded`], for a patch to take out with it (M6
    /// J6b, the `patch` module).
    cut_draws: Vec<u32>,
    /// What a patch works in, kept so a patch allocates nothing new once warm.
    scratch: patch::Scratch,
}

impl Default for DrawList {
    fn default() -> Self {
        Self {
            draws: Vec::new(),
            commands: [(); 2].map(|_| std::array::from_fn(|_| Vec::new())),
            deformed: std::array::from_fn(|_| Vec::new()),
            foliage_instances: 0,
            faded: 0,
            over_limit: 0,
            cullable: Vec::new(),
            orders: Orders::default(),
            cut_draws: Vec::new(),
            scratch: patch::Scratch::default(),
        }
    }
}

/// Where [`list_instance`] puts an instance's draws: a list's own groups, or a patch's fresh ones.
struct Sink<'a> {
    draws: &'a mut Vec<DrawData>,
    commands: &'a mut [[Vec<DrawCommand>; SurfaceVariant::ALL.len()]; 2],
    deformed: &'a mut [Vec<DeformedDraw>; SurfaceVariant::ALL.len()],
    cullable: &'a mut Vec<CullCandidate>,
    cut_draws: &'a mut Vec<u32>,
}

/// What [`list_instance`] listed of an instance beyond its draws: whether any is foliage's, and how many are anime
/// character draws of a cut instance ([`DrawList::faded`]).
#[derive(Clone, Copy, Debug, Default)]
struct Listed {
    foliage: bool,
    faded: u32,
}

/// Lists the instance in `slot`, of `mesh` (`record`), into `sink`: a record per level-0 submesh, numbered from
/// `first_draw`, each with its command in its group, and its cull candidate if it has any. `cut` routes its
/// opaque anime character surfaces through their alpha-tested variants, and `near` its opaque environment
/// surfaces through [`SurfaceVariant::NEAR`]. What [`DrawList::build`] does for each
/// instance, and a patch for each it changes, so the two list an instance alike.
fn list_instance(
    sink: &mut Sink<'_>,
    (slot, mesh, record): (u32, MeshHandle, &MeshRecord),
    (cut, near): (bool, bool),
    first_draw: u32,
    material_kind: &impl Fn(MaterialHandle) -> (MaterialFamily, MaterialFlags),
) -> Listed {
    let (skinned, morphed) =
        record.deform().map_or((false, false), |source| (source.skin.is_some(), source.morphs.is_some()));
    let mut foliage = false;
    let mut fog_card = false;
    let mut faded = 0;
    // Skinned and morphed instances and characters' parts draw level 0 (M5 D4).
    let mut whole = matches!(record.streams, MeshStreams::Deformable(_));
    let first = sink.draws.len();
    for (index, submesh) in record.lods[0].iter().enumerate() {
        let handle = submesh.material.handle;
        let (family, flags) = material_kind(handle);
        let drawn = mesh_draw(family, flags, skinned, morphed);
        debug_assert!(drawn.is_some(), "uploads refuse {family} materials on meshes");
        let Some((mut variant, outline)) = drawn else { continue };
        foliage |= variant.shading == Shading::Foliage;
        fog_card |= variant.shading == Shading::FogCard;
        whole |= matches!(variant.shading, Shading::Character(_));
        if cut && matches!(variant.shading, Shading::Character(_)) {
            if variant.coverage == Coverage::Opaque {
                variant = variant.with_coverage(Coverage::AlphaTest);
            }
            faded += 1;
        }
        if near && variant == SurfaceVariant::environment(Coverage::Opaque) {
            variant = SurfaceVariant::NEAR;
        }
        let (variant, material) = (variant.index(), handle);
        let draw_id = first_draw + to_u32(sink.draws.len() - first);
        sink.draws.push(DrawData {
            instance: slot,
            material: submesh.material.slot,
            dequantize: record.dequantize,
        });
        let indices = submesh.first_index..submesh.first_index + submesh.index_count;
        let submesh_index = to_u32(index);
        match &record.streams {
            MeshStreams::Slab { format, first_vertex } => {
                sink.commands[format_index(*format)][variant].push(DrawCommand {
                    indices,
                    first_vertex: *first_vertex,
                    slot,
                    draw_id,
                    material,
                    mesh,
                    submesh: submesh_index,
                    levels: submesh_levels(record, index),
                    outline,
                    foliage: record.foliage.unwrap_or(0),
                });
            }
            MeshStreams::Deformable(source) => {
                sink.deformed[variant].push(DeformedDraw {
                    indices,
                    slot,
                    surface: source.surface,
                    draw_id,
                    material,
                    mesh,
                    submesh: submesh_index,
                    levels: submesh_levels(record, index),
                    outline,
                });
            }
        }
    }
    let draws = to_u32(sink.draws.len() - first);
    // Every instance with draws is its view's to cull (review RA-O01, M5 D3, the `view_cull` module).
    if draws > 0 {
        let whole = whole || foliage || fog_card;
        sink.cullable.push(CullCandidate { slot, mesh, draws, foliage, fog_card, whole });
        sink.cut_draws.push(faded);
    }
    Listed { foliage, faded }
}

/// What a draw list may hold, so its buffers stay within their limits (review RA-004): the
/// instances in slots below `slots` (the instance buffer's), and at most `draws` draws (the draw
/// records'). Instances are taken whole, in slot order, until one doesn't fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DrawLimits {
    pub slots: u32,
    pub draws: usize,
}

impl DrawLimits {
    /// No limit.
    #[cfg(test)]
    pub(crate) const NONE: Self = Self { slots: u32::MAX, draws: usize::MAX };
}

impl DrawList {
    /// Rebuilds the list from the live `slots`, drawing each submesh with the surface variant
    /// of its material's family and flags (`material_kind`) on its mesh (`pipelines::mesh_draw`),
    /// or for an opaque anime character surface of a fading instance, its alpha-tested variant.
    /// Eye layers then go in their `layer`'s order (M1 C6), and in slot order within a layer.
    /// Instances past `limits` are left out.
    pub(crate) fn build(
        &mut self,
        meshes: &[MeshRecord],
        material_kind: impl Fn(MaterialHandle) -> (MaterialFamily, MaterialFlags),
        layer: impl Fn(MaterialHandle) -> u32,
        slots: &InstanceSlots,
        limits: DrawLimits,
    ) {
        profiling::scope!("DrawList::build");
        self.draws.clear();
        for commands in self.commands.iter_mut().flatten() {
            commands.clear();
        }
        for deformed in &mut self.deformed {
            deformed.clear();
        }
        self.foliage_instances = 0;
        self.faded = 0;
        self.over_limit = 0;
        self.cullable.clear();
        self.cut_draws.clear();
        let mut full = false;
        // In slot order, so every slot after one past the limit is past it too.
        for (slot, mesh) in slots.live().take_while(|&(slot, _)| slot < limits.slots) {
            // An instance of a stale handle was given no mesh (`InstanceSlots::disown`).
            let Some(record) = meshes.get(mesh.index()) else { continue };
            // Whole instances: once one doesn't fit, it and every later one are left out, so a
            // smaller one never slips in after a bigger one that didn't.
            full = full || limits.draws - self.draws.len() < record.lods[0].len();
            if full {
                self.over_limit += to_u32(record.lods[0].len());
                continue;
            }
            let first_draw = to_u32(self.draws.len());
            let listed = list_instance(
                &mut self.sink(),
                (slot, mesh, record),
                (slots.cut(slot), slots.near(slot)),
                first_draw,
                &material_kind,
            );
            self.foliage_instances += u32::from(listed.foliage);
            self.faded += listed.faded;
        }
        // An eye's shadow, iris and highlight layers each blend over the ones before them,
        // whatever order a mesh lists them in. Draw IDs keep slot order within a layer; the
        // sort is in place, so a rebuild allocates nothing new.
        let layers = SurfaceVariant::EYE_LAYERS.index();
        for commands in &mut self.commands {
            commands[layers].sort_unstable_by_key(|command| (layer(command.material), command.draw_id));
        }
        self.deformed[layers].sort_unstable_by_key(|draw| (layer(draw.material), draw.draw_id));
        // Then each view's order within its groups (M5 D1, D2): mesh, level, submesh, record.
        self.orders.build(&self.commands);
    }

    /// The list's own groups, for [`list_instance`].
    fn sink(&mut self) -> Sink<'_> {
        Sink {
            draws: &mut self.draws,
            commands: &mut self.commands,
            deformed: &mut self.deformed,
            cullable: &mut self.cullable,
            cut_draws: &mut self.cut_draws,
        }
    }

    /// Surface draws of `variant`.
    pub(crate) fn len(&self, variant: SurfaceVariant) -> usize {
        let index = variant.index();
        self.commands.iter().map(|commands| commands[index].len()).sum::<usize>() + self.deformed[index].len()
    }

    /// Outline hulls.
    pub(crate) fn outlines(&self) -> usize {
        let commands = self.commands.iter().flatten().flatten().filter(|command| command.outline).count();
        commands + self.deformed.iter().flatten().filter(|draw| draw.outline).count()
    }
}

fn to_u32(len: usize) -> u32 {
    u32::try_from(len).expect("instance and draw counts fit the u32 GPU indices")
}

/// The levels at which `record`'s level-0 submesh `submesh` has triangles, as bits
/// ([`DrawCommand::levels`]).
fn submesh_levels(record: &MeshRecord, submesh: usize) -> u8 {
    let levels = record.lods.iter().take(crate::levels::MAX_LEVELS);
    levels.enumerate().fold(0, |bits, (level, draws)| {
        let drawn = draws.get(submesh).is_some_and(|draw| draw.index_count > 0);
        if drawn { bits | 1 << level } else { bits }
    })
}

/// Whether an instance's character cuts its pixels: it fades or dissolves.
fn is_cut(data: &InstanceData) -> bool {
    data.fade > 0.0 || data.dissolve > 0.0
}

#[cfg(test)]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use sapphire_assets::mesh::PositionFormat;

    use super::*;
    use crate::MeshInstance;
    use crate::gpu_types::Dequantize;
    use crate::mesh_pool::{DeformSource, Placement, SubmeshDraw, SubmeshMaterial};
    use crate::pipelines::{Coverage, Part};

    /// Material `slot`, uploaded as handle `slot + 10`.
    fn material(slot: u32) -> SubmeshMaterial {
        SubmeshMaterial { handle: MaterialHandle::from_raw(slot + 10), slot }
    }

    fn instance(id: u64, mesh: u32, x: f32) -> MeshInstance {
        MeshInstance {
            id: InstanceId(id),
            mesh: MeshHandle::from_raw(mesh),
            transform: Mat4::from_translation(Vec3::new(x, 0.0, 0.0)),
        }
    }

    pub(super) fn deltas(changed: &[MeshInstance], removed: &[u64]) -> InstanceDeltas {
        InstanceDeltas {
            changed: changed.to_vec(),
            removed: removed.iter().copied().map(InstanceId).collect(),
            cells: Vec::new(),
            reaches: Vec::new(),
            unfading: Vec::new(),
        }
    }

    fn slot_of(slots: &InstanceSlots, id: u64) -> Option<u32> {
        slots.ids.get(&InstanceId(id)).copied()
    }

    /// The slot's mirrored x translation.
    fn x(slots: &InstanceSlots, slot: u32) -> f32 {
        slots.data[slot as usize].world_from_object[3][0]
    }

    /// Flushes and returns the runs written: (first slot, slot count).
    fn flushed(slots: &mut InstanceSlots) -> Vec<(u32, usize)> {
        let mut runs = Vec::new();
        slots.flush(u32::MAX, |first, data| runs.push((first, data.len())));
        runs
    }

    /// A pose's bounds stay with the slot's pose and its mesh: a new mesh or a new instance in the
    /// slot starts from cooked bounds, and only a change is listed.
    #[test]
    fn posed_bounds_last_as_long_as_the_pose() {
        let cooked = Sphere { center: Vec3::ZERO, radius: 1.0 };
        let reaching = Sphere { center: Vec3::new(0.0, 0.0, 2.0), radius: 3.0 };
        let record = MeshRecord {
            streams: MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex: 0 },
            dequantize: Dequantize::default(),
            lods: Vec::new(),
            texel_density: Default::default(),
            lod_vertices: Vec::new(),
            lod_errors: Vec::new(),
            placement: Placement::default(),
            slots: Vec::new(),
            proxy: None,
            bounds: cooked,
            half: Vec3::ONE,
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage: None,
        };
        let meshes = [record.clone(), record];
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(10, 0, 2.0)], &[]));
        let slot = slot_of(&slots, 10).expect("live");
        assert_eq!(slots.world_bounds(slot, &meshes), Some(Sphere { center: Vec3::X * 2.0, radius: 1.0 }));

        slots.set_posed(slot, Some(reaching));
        assert_eq!(slots.reposed(), [slot]);
        assert_eq!(slots.posed(slot), Some(reaching));
        let placed = Sphere { center: Vec3::new(2.0, 0.0, 2.0), radius: 3.0 };
        assert_eq!(slots.world_bounds(slot, &meshes), Some(placed), "placed by its transform");

        // The next frame's the same pose: nothing to do.
        slots.apply(&deltas(&[], &[]));
        assert!(slots.reposed().is_empty());
        slots.set_posed(slot, Some(reaching));
        assert!(slots.reposed().is_empty());

        // Moving keeps it, a new mesh doesn't.
        slots.apply(&deltas(&[instance(10, 0, 3.0)], &[]));
        assert_eq!(slots.posed(slot), Some(reaching));
        slots.apply(&deltas(&[instance(10, 1, 3.0)], &[]));
        assert_eq!(slots.posed(slot), None);

        // Nor does whatever takes the slot next.
        slots.set_posed(slot, Some(reaching));
        slots.apply(&deltas(&[], &[10]));
        assert_eq!(slots.posed(slot), None, "a free slot has none");
        assert_eq!(slots.world_bounds(slot, &meshes), None);
        slots.set_posed(slot, Some(reaching));
        slots.apply(&deltas(&[instance(20, 0, 0.0)], &[]));
        assert_eq!(slot_of(&slots, 20), Some(slot), "reused");
        assert_eq!(slots.posed(slot), None);
        assert_eq!(slots.world_bounds(slot, &meshes), Some(cooked));

        // A move changes the stretch even if neither the mesh nor the pose changes.
        slots.set_posed(slot, Some(reaching));
        let mut transform = Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
        transform.y_axis.x = 1.0;
        let sheared = MeshInstance { transform, ..instance(20, 0, 0.0) };
        assert!(!slots.apply(&deltas(&[sheared], &[])));
        assert_eq!(slots.world_bounds(slot, &meshes), Some(reaching.transformed(transform)));
        assert_eq!(slots.stretch(slot).to_bits(), max_stretch(transform).to_bits());
        assert!(slots.moved(slot));
        flushed(&mut slots);
        assert!(!slots.moved(slot));
        assert_eq!(slots.world_bounds(slot, &meshes), Some(reaching.transformed(transform)));
        slots.apply(&deltas(&[instance(30, 0, 0.0)], &[20]));
        assert_eq!(slot_of(&slots, 30), Some(slot));
        assert_eq!(slots.stretch(slot), 1.0);
        assert_eq!(slots.world_bounds(slot, &meshes), Some(cooked));
    }

    #[test]
    fn adds_get_slots_in_order_and_are_uploaded() {
        let mut slots = InstanceSlots::default();
        assert!(slots.apply(&deltas(&[instance(10, 0, 1.0), instance(20, 1, 2.0)], &[])));
        assert_eq!((slot_of(&slots, 10), slot_of(&slots, 20)), (Some(0), Some(1)));
        assert_eq!((slots.len(), slots.live_count()), (2, 2));
        assert_eq!(x(&slots, 1), 2.0);
        assert_eq!(flushed(&mut slots), [(0, 2)]);
        assert_eq!(flushed(&mut slots), [], "flushing marks the slots clean");
    }

    #[test]
    fn transform_changes_keep_the_slot_and_the_draw_list() {
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(10, 0, 1.0), instance(20, 0, 2.0)], &[]));
        flushed(&mut slots);

        assert!(!slots.apply(&deltas(&[instance(20, 0, 5.0)], &[])), "a move keeps every draw");
        assert_eq!(slot_of(&slots, 20), Some(1));
        assert_eq!(x(&slots, 1), 5.0);
        assert_eq!(flushed(&mut slots), [(1, 1)], "only the moved slot is uploaded");
        assert_eq!(flushed(&mut slots), [(1, 1)], "and again once it comes to rest");
        assert_eq!(flushed(&mut slots), []);

        assert!(slots.apply(&deltas(&[instance(20, 3, 5.0)], &[])), "a mesh change rebuilds the draws");
        assert_eq!(slot_of(&slots, 20), Some(1));
        assert_eq!((slots.freed(), slots.meshed()), (&[][..], &[1][..]));
        assert_eq!(slots.mesh(1), Some(MeshHandle::from_raw(3)));

        // Changed twice before an upload: listed once, with the latest data.
        slots.apply(&deltas(&[instance(10, 0, 7.0)], &[]));
        slots.apply(&deltas(&[instance(10, 0, 8.0)], &[]));
        assert_eq!(x(&slots, 0), 8.0);
        assert_eq!(flushed(&mut slots), [(0, 2)]);
    }

    #[test]
    fn moved_instances_are_drawn_from_where_the_last_drawn_frame_left_them() {
        let previous_x =
            |slots: &InstanceSlots, slot: u32| slots.data[slot as usize].previous_world_from_object[3][0];
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(1, 0, 1.0)], &[]));
        assert_eq!(previous_x(&slots, 0), 1.0, "a new instance starts at rest");
        flushed(&mut slots);

        // Two packets prepared before a frame is drawn: the motion spans both.
        slots.apply(&deltas(&[instance(1, 0, 2.0)], &[]));
        slots.apply(&deltas(&[instance(1, 0, 3.0)], &[]));
        assert_eq!((previous_x(&slots, 0), x(&slots, 0)), (1.0, 3.0));
        let mut written = Vec::new();
        slots.flush(u32::MAX, |_, data| {
            written
                .extend(data.iter().map(|d| (d.previous_world_from_object[3][0], d.world_from_object[3][0])))
        });
        assert_eq!(written, [(1.0, 3.0)]);

        // Held still: drawn once more at rest, then no more uploads.
        written.clear();
        slots.flush(u32::MAX, |_, data| {
            written
                .extend(data.iter().map(|d| (d.previous_world_from_object[3][0], d.world_from_object[3][0])))
        });
        assert_eq!(written, [(3.0, 3.0)]);
        assert_eq!(flushed(&mut slots), []);

        // Moving again right after a move continues from the last drawn frame.
        slots.apply(&deltas(&[instance(1, 0, 4.0)], &[]));
        flushed(&mut slots);
        slots.apply(&deltas(&[instance(1, 0, 6.0)], &[]));
        assert_eq!(previous_x(&slots, 0), 4.0);
    }

    #[test]
    fn removals_free_slots_for_reuse_and_ids_stay_stable() {
        let mut slots = InstanceSlots::default();
        let three = [instance(1, 0, 0.0), instance(2, 0, 0.0), instance(3, 0, 0.0)];
        slots.apply(&deltas(&three, &[]));
        flushed(&mut slots);

        assert!(slots.apply(&deltas(&[], &[1, 2])));
        assert_eq!((slots.freed(), slots.meshed()), (&[0, 1][..], &[][..]));
        assert_eq!((slots.mesh(0), slots.mesh(2)), (None, Some(MeshHandle::from_raw(0))));
        assert_eq!((slots.len(), slots.live_count()), (3, 1));
        assert_eq!(slot_of(&slots, 3), Some(2), "survivors keep their slot");
        assert_eq!(slots.live().collect::<Vec<_>>(), [(2, MeshHandle::from_raw(0))]);
        assert_eq!(flushed(&mut slots), [], "a removal uploads nothing");

        // New instances fill the freed slots, most recently freed first, before growing.
        slots.apply(&deltas(&[instance(4, 0, 0.0), instance(5, 0, 0.0), instance(6, 0, 0.0)], &[]));
        assert_eq!([4, 5, 6].map(|id| slot_of(&slots, id)), [Some(1), Some(0), Some(3)]);
        assert_eq!(slot_of(&slots, 3), Some(2));
        assert_eq!(slots.len(), 4);
    }

    /// What's near the eye follows the box, not the sphere, comes and goes with the eye and with the instance, and
    /// never takes one that doesn't fade.
    #[test]
    fn instances_near_the_eye_are_followed_as_they_come_and_go() {
        // A wall 20 m wide and a hand thick, its sphere reaching 10 m out of its face.
        let wall = MeshRecord {
            streams: MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex: 0 },
            dequantize: Dequantize::default(),
            lods: Vec::new(),
            texel_density: Default::default(),
            lod_vertices: Vec::new(),
            lod_errors: Vec::new(),
            placement: Placement::default(),
            slots: Vec::new(),
            proxy: None,
            bounds: Sphere { center: Vec3::ZERO, radius: 10.3 },
            half: Vec3::new(0.05, 2.5, 10.0),
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage: None,
        };
        let meshes = [wall];
        let reach = |x: f32| {
            let eye = Vec3::new(x, 1.0, 6.0);
            let camera = crate::CameraData::look_at(eye, eye + Vec3::X, Vec3::Y, 0.9, 1.0, 0.05);
            let solid_fade = crate::DepthFade { whole: 1.6, gone: 0.4 };
            Reach::of(&crate::ViewData { solid_fade, ..crate::ViewData::new(camera) })
        };
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(1, 0, 0.0), instance(2, 0, 9.0), instance(3, 0, 9.0)], &[]));
        slots.apply(&InstanceDeltas { unfading: vec![InstanceId(3)], ..InstanceDeltas::default() });
        let mut changed = Vec::new();
        let mut near = |slots: &mut InstanceSlots, reach| {
            slots.follow_near(reach, &meshes, &mut changed);
            let near: Vec<u32> = (0..3).filter(|&slot| slots.near(slot)).collect();
            (near, changed.clone())
        };
        assert_eq!(near(&mut slots, reach(-3.0)), (vec![], vec![]), "within the sphere, past the box");
        assert_eq!(near(&mut slots, reach(-1.5)), (vec![0], vec![0]), "it comes");
        assert_eq!(near(&mut slots, reach(-1.5)), (vec![0], vec![]), "and stays");
        assert_eq!(
            near(&mut slots, reach(7.5)),
            (vec![1], vec![0, 1]),
            "one goes and one comes, not the unfading"
        );
        // The wall's face is at 8.95, and the reach its 1.6 m over the cosine of the angle out to a corner.
        let line = 8.95 - 1.6 * (1.0 + 2.0 * 0.45_f32.tan().powi(2)).sqrt();
        assert_eq!(near(&mut slots, reach(line - 0.05)), (vec![1], vec![]), "one just past the line stays");
        assert_eq!(near(&mut slots, reach(line - 0.2)), (vec![], vec![1]), "and goes a little farther on");
        assert_eq!(near(&mut slots, reach(line - 0.05)), (vec![], vec![]), "and comes only within it");
        assert_eq!(near(&mut slots, reach(7.5)), (vec![1], vec![1]));
        assert_eq!(near(&mut slots, None), (vec![], vec![1]), "a view that doesn't ask has none");
        assert_eq!(near(&mut slots, reach(7.5)), (vec![1], vec![1]));
        // An instance that moves keeps saying it never fades; one in its freed slot doesn't.
        slots.apply(&deltas(&[instance(3, 0, 8.0)], &[2]));
        assert_eq!(near(&mut slots, reach(7.5)), (vec![], vec![1]), "a removed one goes");
        slots.apply(&deltas(&[], &[3]));
        slots.apply(&deltas(&[instance(4, 0, 8.0)], &[]));
        assert_eq!(near(&mut slots, reach(7.5)).0, [slot_of(&slots, 4).expect("it stands")]);
    }

    #[test]
    fn a_mesh_replaced_in_place_lists_its_live_instances_once() {
        let mut slots = InstanceSlots::default();
        let instances = [instance(1, 0, 0.0), instance(2, 1, 0.0), instance(3, 0, 0.0)];
        slots.apply(&deltas(&instances, &[]));
        slots.apply(&deltas(&[], &[3]));
        slots.remesh(MeshHandle::from_raw(0));
        slots.remesh(MeshHandle::from_raw(0));
        // The next packet lists mesh 0's live instances as given a mesh, which rebuilds the draw
        // list and starts their skinning outputs over; a removed one isn't.
        assert!(slots.apply(&deltas(&[], &[])));
        assert_eq!(slots.meshed(), [0]);
        assert!(!slots.apply(&deltas(&[], &[])), "only once");
        assert_eq!(slots.meshed(), [] as [u32; 0]);
    }

    #[test]
    fn a_remesh_and_a_redirect_share_one_changed_slot() {
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(1, 0, 0.0)], &[]));
        slots.remesh(MeshHandle::from_raw(0));
        assert!(slots.apply(&deltas(&[instance(1, 1, 0.0)], &[])));
        assert_eq!(slots.meshed(), [0]);
        assert_eq!(slots.mesh(0), Some(MeshHandle::from_raw(1)));
        let mut changes = ListChanges::default();
        changes.slots_changed(&slots);
        assert_eq!(changes.whole, None);
        assert_eq!(changes.slots, [0]);
    }

    #[test]
    fn removed_then_added_in_one_packet_survives_and_unknown_removals_are_ignored() {
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(1, 0, 0.0)], &[]));
        assert!(!slots.apply(&deltas(&[], &[42, 42])), "unknown IDs change nothing");

        // Removals apply first, so the instance comes back (into the slot it just freed).
        assert!(slots.apply(&deltas(&[instance(1, 2, 3.0)], &[1])));
        assert_eq!((slots.freed(), slots.meshed()), (&[0][..], &[0][..]));
        assert_eq!(slot_of(&slots, 1), Some(0));
        assert_eq!(slots.live().collect::<Vec<_>>(), [(0, MeshHandle::from_raw(2))]);
        assert_eq!(x(&slots, 0), 3.0);
    }

    #[test]
    fn character_entries_upload_only_when_they_change() {
        let character = |slots: &InstanceSlots, slot: u32| slots.data[slot as usize].character;
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(1, 0, 0.0), instance(2, 0, 0.0)], &[]));
        flushed(&mut slots);
        assert_eq!(character(&slots, 1), 0, "new instances read the world's key light");

        slots.set_character(1, 3);
        slots.set_character(1, 3);
        assert_eq!(character(&slots, 1), 3);
        assert_eq!(flushed(&mut slots), [(1, 1)], "uploaded once");
        slots.set_character(1, 3);
        assert_eq!(flushed(&mut slots), [], "unchanged: nothing to upload");

        // A freed slot is left alone; reused, it starts over at the world's key light.
        slots.apply(&deltas(&[], &[2]));
        slots.set_character(1, 5);
        assert_eq!((character(&slots, 1), flushed(&mut slots)), (3, vec![]));
        slots.apply(&deltas(&[instance(3, 0, 0.0)], &[]));
        assert_eq!((slot_of(&slots, 3), character(&slots, 1)), (Some(1), 0));
    }

    #[test]
    fn flush_coalesces_consecutive_slots() {
        let mut slots = InstanceSlots::default();
        let ids: Vec<_> = (0..8).map(|id| instance(id, 0, 0.0)).collect();
        slots.apply(&deltas(&ids, &[]));
        flushed(&mut slots);
        let changed: Vec<_> = [5, 1, 2, 3, 7].into_iter().map(|id| instance(id, 0, 1.0)).collect();
        slots.apply(&deltas(&changed, &[]));
        assert_eq!(flushed(&mut slots), [(1, 3), (5, 1), (7, 1)]);
    }

    #[test]
    fn slots_past_the_limit_are_never_written() {
        // Review RA-004: the instance buffer holds 5 slots.
        let mut slots = InstanceSlots::default();
        let flushed = |slots: &mut InstanceSlots| {
            let mut runs = Vec::new();
            slots.flush(5, |first, data| runs.push((first, data.len())));
            runs
        };
        let ids: Vec<_> = (0..8).map(|id| instance(id, 0, 0.0)).collect();
        slots.apply(&deltas(&ids, &[]));
        assert_eq!((slots.live_past(4), slots.live_past(5), slots.live_past(8)), (4, 3, 0));
        assert_eq!(flushed(&mut slots), [(0, 5)]);
        let moved: Vec<_> = [6, 2, 4, 5].into_iter().map(|id| instance(id, 0, 1.0)).collect();
        slots.apply(&deltas(&moved, &[]));
        assert_eq!(flushed(&mut slots), [(2, 1), (4, 1)], "and the moved ones past it settle unwritten");
        assert_eq!(flushed(&mut slots), [(2, 1), (4, 1)]);
        assert_eq!(flushed(&mut slots), []);
        // Freed slots are reused most recently freed first: one past the limit, whose new
        // instance doesn't draw, then one within it, whose new instance does.
        slots.apply(&deltas(&[], &[1, 6]));
        assert_eq!(slots.live_past(5), 2);
        slots.apply(&deltas(&[instance(9, 0, 0.0)], &[]));
        assert_eq!((slot_of(&slots, 9), slots.live_past(5)), (Some(6), 3), "the last freed goes first");
        slots.apply(&deltas(&[instance(10, 0, 0.0)], &[]));
        assert_eq!(slot_of(&slots, 10), Some(1));
        assert_eq!(flushed(&mut slots), [(1, 1)]);
    }

    #[test]
    fn draw_lists_take_whole_instances_within_their_limits() {
        let identity = Dequantize { position_scale: [1.0; 3], ..Dequantize::default() };
        let submesh =
            |first_index| SubmeshDraw { first_index, index_count: 3, mesh_slot: 0, material: material(0) };
        let mesh = |lod: Vec<SubmeshDraw>| MeshRecord {
            streams: MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex: 0 },
            dequantize: identity,
            lods: vec![lod],
            texel_density: Default::default(),
            lod_vertices: vec![3],
            lod_errors: vec![0.0],
            placement: Placement::default(),
            slots: Vec::new(),
            proxy: None,
            bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
            half: Vec3::ONE,
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage: None,
        };
        // One draw, then two.
        let meshes = [mesh(vec![submesh(0)]), mesh(vec![submesh(0), submesh(3)])];
        let kind = |_| (MaterialFamily::Environment, MaterialFlags::empty());
        let mut slots = InstanceSlots::default();
        // Slots 0 to 3: one, two, one and two draws.
        let ids = [instance(0, 0, 0.0), instance(1, 1, 0.0), instance(2, 0, 0.0), instance(3, 1, 0.0)];
        slots.apply(&deltas(&ids, &[]));
        let mut list = DrawList::default();
        let drawn = |list: &DrawList| -> Vec<u32> { list.draws.iter().map(|draw| draw.instance).collect() };
        // Draw limits just above, at and just below what the instances need, and below what the
        // second needs: it is left out whole, and the third, which would fit, with it.
        for (draws, expected, over) in [
            (7, vec![0, 1, 1, 2, 3, 3], 0),
            (6, vec![0, 1, 1, 2, 3, 3], 0),
            (5, vec![0, 1, 1, 2], 2),
            (2, vec![0], 5),
        ] {
            list.build(&meshes, kind, |_| 0, &slots, DrawLimits { slots: u32::MAX, draws });
            assert_eq!((drawn(&list), list.over_limit), (expected, over), "room for {draws} draws");
        }
        // Slot limits: the instances in later slots aren't listed (their count is the scene's).
        for (limit, expected) in
            [(5, vec![0, 1, 1, 2, 3, 3]), (4, vec![0, 1, 1, 2, 3, 3]), (3, vec![0, 1, 1, 2])]
        {
            list.build(&meshes, kind, |_| 0, &slots, DrawLimits { slots: limit, draws: usize::MAX });
            assert_eq!((drawn(&list), list.over_limit), (expected, 0), "room for {limit} slots");
        }
    }

    #[test]
    fn draw_list_expands_live_slots_into_one_draw_per_lod0_submesh() {
        let quantized = Dequantize {
            position_offset: [-1.0; 3],
            position_scale: [2.0; 3],
            uv_transform: [0.0, 0.0, 1.0, 1.0],
        };
        let identity = Dequantize { position_offset: [0.0; 3], position_scale: [1.0; 3], ..quantized };
        let slab = |format, first_vertex| MeshStreams::Slab { format, first_vertex };
        // The draw list reads only the streams, dequantization and LODs.
        let record = || MeshRecord {
            streams: slab(PositionFormat::Unorm16, 0),
            dequantize: quantized,
            lods: Vec::new(),
            texel_density: Default::default(),
            lod_vertices: Vec::new(),
            lod_errors: Vec::new(),
            placement: Placement::default(),
            slots: Vec::new(),
            proxy: None,
            bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
            half: Vec3::ONE,
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage: None,
        };
        let meshes = [
            MeshRecord {
                streams: slab(PositionFormat::Unorm16, 0),
                dequantize: quantized,
                lods: vec![
                    vec![SubmeshDraw { first_index: 0, index_count: 6, mesh_slot: 0, material: material(0) }],
                    vec![SubmeshDraw { first_index: 6, index_count: 3, mesh_slot: 0, material: material(0) }],
                ],
                texel_density: Default::default(),
                lod_vertices: vec![24, 12],
                lod_errors: vec![0.0, 0.0],
                ..record()
            },
            MeshRecord {
                streams: slab(PositionFormat::Unorm16, 24),
                dequantize: quantized,
                lods: vec![vec![
                    SubmeshDraw { first_index: 9, index_count: 3, mesh_slot: 1, material: material(1) },
                    SubmeshDraw { first_index: 12, index_count: 12, mesh_slot: 2, material: material(2) },
                ]],
                texel_density: Default::default(),
                lod_vertices: vec![8],
                lod_errors: vec![0.0],
                ..record()
            },
            MeshRecord {
                streams: slab(PositionFormat::Float32, 0),
                dequantize: identity,
                lods: vec![vec![SubmeshDraw {
                    first_index: 24,
                    index_count: 3,
                    mesh_slot: 3,
                    material: material(3),
                }]],
                texel_density: Default::default(),
                lod_vertices: vec![3],
                lod_errors: vec![0.0],
                ..record()
            },
            MeshRecord {
                streams: MeshStreams::Deformable(DeformSource { surface: 90, ..DeformSource::default() }),
                dequantize: identity,
                lods: vec![vec![SubmeshDraw {
                    first_index: 27,
                    index_count: 6,
                    mesh_slot: 4,
                    material: material(4),
                }]],
                texel_density: Default::default(),
                lod_vertices: vec![4],
                lod_errors: vec![0.0],
                ..record()
            },
        ];
        let mut slots = InstanceSlots::default();
        let instances = [
            instance(1, 0, 0.0),
            instance(2, 1, 0.0),
            instance(3, 0, 0.0),
            instance(4, 2, 0.0),
            instance(5, 3, 0.0),
        ];
        slots.apply(&deltas(&instances, &[]));
        slots.apply(&deltas(&[], &[1]));
        // Handle 12 (slot 2) is alpha-tested, 13 transparent with an outline it won't draw, 14
        // has no outline, and 11 is a face; all are anime character materials.
        let flags = |handle: MaterialHandle| {
            let flags = match handle.index() {
                11 => MaterialFlags::FACE | MaterialFlags::OUTLINE,
                12 => MaterialFlags::ALPHA_TEST | MaterialFlags::OUTLINE,
                13 => MaterialFlags::TRANSPARENT | MaterialFlags::OUTLINE,
                14 => MaterialFlags::empty(),
                _ => MaterialFlags::OUTLINE,
            };
            (MaterialFamily::AnimeCharacter, flags)
        };
        let mut list = DrawList::default();
        list.build(&meshes, flags, |_| 0, &slots, DrawLimits::NONE);

        // Slot 0 is free; draws refer to instances by slot, carry their mesh's dequantization,
        // and draw LOD0.
        let draw = |instance, material, dequantize| DrawData { instance, material, dequantize };
        assert_eq!(
            list.draws,
            [
                draw(1, 1, quantized),
                draw(1, 2, quantized),
                draw(2, 0, quantized),
                draw(3, 3, identity),
                draw(4, 4, identity)
            ]
        );
        // Grouped by format, then by surface variant, in slot order within each group.
        let character = |coverage, part| SurfaceVariant::character(coverage, part).index();
        let (opaque, face) =
            (character(Coverage::Opaque, Part::Body), character(Coverage::Opaque, Part::Face));
        let alpha_test = character(Coverage::AlphaTest, Part::Body);
        let transparent = character(Coverage::Transparent, Part::Body);
        let [unorm16_variants, float32_variants] = &list.commands;
        let (unorm16, unorm16_face) = (&unorm16_variants[opaque], &unorm16_variants[face]);
        let (unorm16_alpha_test, unorm16_transparent) =
            (&unorm16_variants[alpha_test], &unorm16_variants[transparent]);
        let (float32, float32_transparent) = (&float32_variants[opaque], &float32_variants[transparent]);
        // Each names its instance's slot and its material (by material slot), and its level-0
        // submesh and the levels it has triangles at: material 2 is mesh 1's second submesh, and
        // mesh 0 (material 0) has two levels.
        let command = |indices, first_vertex, instance, draw_id, slot: u32, outline| DrawCommand {
            indices,
            first_vertex,
            slot: instance,
            draw_id,
            material: MaterialHandle::from_raw(slot + 10),
            mesh: slots.mesh(instance).expect("live"),
            submesh: u32::from(slot == 2),
            levels: if slot == 0 { 0b11 } else { 0b1 },
            outline,
            foliage: 0,
        };
        assert_eq!(unorm16[..], [command(0..6, 0, 2, 2, 0, true)]);
        assert_eq!(unorm16_face[..], [command(9..12, 24, 1, 0, 1, true)], "a face of its own");
        assert_eq!(unorm16_alpha_test[..], [command(12..24, 24, 1, 1, 2, true)]);
        assert!(unorm16_transparent.is_empty());
        assert!(float32.is_empty());
        assert_eq!(float32_transparent[..], [command(24..27, 0, 3, 3, 3, false)], "transparent: no outline");
        let [deformed_opaque, ..] = &list.deformed;
        let material = MaterialHandle::from_raw(14);
        assert_eq!(
            deformed_opaque[..],
            [DeformedDraw {
                indices: 27..33,
                slot: 4,
                surface: 90,
                draw_id: 4,
                material,
                mesh: MeshHandle::from_raw(3),
                submesh: 0,
                levels: 1,
                outline: false
            }]
        );
        // Draws per variant: `[opaque, face, alpha-tested, transparent]` bodies and faces.
        let lens = |[o, f, a, t]: [usize; 4]| {
            let mut lens = [0; SurfaceVariant::ALL.len()];
            (lens[opaque], lens[face], lens[alpha_test], lens[transparent]) = (o, f, a, t);
            lens
        };
        let found = SurfaceVariant::ALL.map(|variant| list.len(variant));
        assert_eq!((found, list.outlines(), list.foliage_instances), (lens([2, 1, 1, 1]), 3, 0));

        // Rebuilding reuses the vectors instead of appending.
        slots.apply(&deltas(&[], &[3, 5]));
        list.build(&meshes, flags, |_| 0, &slots, DrawLimits::NONE);
        assert_eq!(list.draws.len(), 3);
        assert_eq!(SurfaceVariant::ALL.map(|variant| list.len(variant)), lens([0, 1, 1, 1]));
    }

    #[test]
    fn families_mix_in_a_mesh_and_draws_group_by_pipeline() {
        let identity = Dequantize { position_scale: [1.0; 3], ..Dequantize::default() };
        let submesh = |first_index, slot| SubmeshDraw {
            first_index,
            index_count: 3,
            mesh_slot: slot,
            material: material(slot),
        };
        // One mesh whose submeshes alternate between the families (a fog card among them), and a
        // second, skinned one.
        let meshes = [
            MeshRecord {
                streams: MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex: 8 },
                dequantize: identity,
                lods: vec![vec![
                    submesh(0, 0),
                    submesh(3, 1),
                    submesh(6, 2),
                    submesh(9, 3),
                    submesh(12, 4),
                    submesh(21, 5),
                ]],
                texel_density: Default::default(),
                lod_vertices: vec![8],
                lod_errors: vec![0.0],
                placement: Placement::default(),
                slots: Vec::new(),
                proxy: None,
                bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
                half: Vec3::ONE,
                palette_reach: Vec::new(),
                joint_sets: Default::default(),
                morph_reach: Vec::new(),
                foliage: None,
            },
            MeshRecord {
                streams: MeshStreams::Deformable(DeformSource::default()),
                dequantize: identity,
                lods: vec![vec![submesh(15, 1), submesh(18, 0)]],
                texel_density: Default::default(),
                lod_vertices: vec![4],
                lod_errors: vec![0.0],
                placement: Placement::default(),
                slots: Vec::new(),
                proxy: None,
                bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
                half: Vec3::ONE,
                palette_reach: Vec::new(),
                joint_sets: Default::default(),
                morph_reach: Vec::new(),
                foliage: None,
            },
        ];
        // Handles 10 and 12 are anime character materials (12 a face), 11, 13 and 14 environment
        // ones: opaque, alpha-tested, and transparent asking for an outline it never draws; 15 is
        // a fog card.
        let kind = |handle: MaterialHandle| match handle.index() {
            10 => (MaterialFamily::AnimeCharacter, MaterialFlags::OUTLINE),
            12 => (MaterialFamily::AnimeCharacter, MaterialFlags::FACE | MaterialFlags::OUTLINE),
            11 => (MaterialFamily::Environment, MaterialFlags::empty()),
            13 => (MaterialFamily::Environment, MaterialFlags::ALPHA_TEST),
            15 => (MaterialFamily::FogCard, MaterialFlags::TRANSPARENT),
            _ => (MaterialFamily::Environment, MaterialFlags::TRANSPARENT | MaterialFlags::OUTLINE),
        };
        let mut slots = InstanceSlots::default();
        slots.apply(&deltas(&[instance(1, 0, 0.0), instance(2, 1, 0.0), instance(3, 0, 1.0)], &[]));
        let mut list = DrawList::default();
        list.build(&meshes, kind, |_| 0, &slots, DrawLimits::NONE);

        // Each variant is a pipeline: its draws gather from every instance and submesh, in slot
        // order, whatever order the submeshes alternate in.
        let static_draws = |variant: SurfaceVariant| -> Vec<(u32, MaterialHandle, bool)> {
            list.commands[format_index(PositionFormat::Unorm16)][variant.index()]
                .iter()
                .map(|command| (command.indices.start, command.material, command.outline))
                .collect()
        };
        let (character, environment) = (MaterialHandle::from_raw(10), MaterialHandle::from_raw(11));
        assert_eq!(
            static_draws(SurfaceVariant::character(Coverage::Opaque, Part::Body)),
            [(0, character, true), (0, character, true)]
        );
        assert_eq!(
            static_draws(SurfaceVariant::character(Coverage::Opaque, Part::Face)),
            [(6, MaterialHandle::from_raw(12), true), (6, MaterialHandle::from_raw(12), true)]
        );
        assert_eq!(
            static_draws(SurfaceVariant::environment(Coverage::Opaque)),
            [(3, environment, false), (3, environment, false)],
            "the environment draws no hull"
        );
        assert_eq!(
            static_draws(SurfaceVariant::environment(Coverage::AlphaTest)),
            [(9, MaterialHandle::from_raw(13), false), (9, MaterialHandle::from_raw(13), false)]
        );
        assert_eq!(
            static_draws(SurfaceVariant::environment(Coverage::Transparent)),
            [(12, MaterialHandle::from_raw(14), false), (12, MaterialHandle::from_raw(14), false)],
            "transparent and environment: no outline either way"
        );
        assert_eq!(
            static_draws(SurfaceVariant::FOG_CARD),
            [(21, MaterialHandle::from_raw(15), false), (21, MaterialHandle::from_raw(15), false)],
            "fog cards: transparent, without a hull"
        );
        // The skinned instance's two families land in their variants' deformed groups.
        let deformed = |variant: SurfaceVariant| -> Vec<u32> {
            list.deformed[variant.index()].iter().map(|draw| draw.indices.start).collect()
        };
        assert_eq!(deformed(SurfaceVariant::environment(Coverage::Opaque)), [15]);
        assert_eq!(deformed(SurfaceVariant::OPAQUE), [18]);
        assert_eq!(list.draws.len(), 14, "every submesh of every instance");
        assert_eq!(list.outlines(), 5, "the anime character draws' hulls alone");
        let instances: Vec<u32> = list.draws.iter().map(|draw| draw.instance).collect();
        assert_eq!(instances, [0, 0, 0, 0, 0, 0, 1, 1, 2, 2, 2, 2, 2, 2], "records follow the slots");
    }

    #[test]
    fn foliage_draws_carry_their_stream_and_count_their_instances() {
        use crate::pipelines::Coverage;
        let identity = Dequantize { position_scale: [1.0; 3], ..Dequantize::default() };
        let submesh = |first_index, slot| SubmeshDraw {
            first_index,
            index_count: 3,
            mesh_slot: slot,
            material: material(slot),
        };
        let mesh = |first_vertex, foliage, lod: Vec<SubmeshDraw>| MeshRecord {
            streams: MeshStreams::Slab { format: PositionFormat::Unorm16, first_vertex },
            dequantize: identity,
            lods: vec![lod],
            texel_density: Default::default(),
            lod_vertices: vec![4],
            lod_errors: vec![0.0],
            placement: Placement::default(),
            slots: Vec::new(),
            proxy: None,
            bounds: Sphere { center: Vec3::ZERO, radius: 1.0 },
            half: Vec3::ONE,
            palette_reach: Vec::new(),
            joint_sets: Default::default(),
            morph_reach: Vec::new(),
            foliage,
        };
        // A tree (opaque wood and alpha-tested leaves), a patch of grass, and a rock.
        let meshes = [
            mesh(0, Some(0), vec![submesh(0, 0), submesh(3, 1)]),
            mesh(4, Some(4), vec![submesh(6, 1)]),
            mesh(8, None, vec![submesh(9, 2)]),
        ];
        // Handle 10 is opaque foliage, 11 alpha-tested foliage, 12 an environment material.
        let kind = |handle: MaterialHandle| match handle.index() {
            10 => (MaterialFamily::Foliage, MaterialFlags::empty()),
            11 => (MaterialFamily::Foliage, MaterialFlags::ALPHA_TEST),
            _ => (MaterialFamily::Environment, MaterialFlags::empty()),
        };
        let mut slots = InstanceSlots::default();
        let trees = [instance(1, 0, 0.0), instance(2, 0, 5.0)];
        slots.apply(&deltas(&[trees[0], trees[1], instance(3, 1, 0.0), instance(4, 2, 0.0)], &[]));
        let mut list = DrawList::default();
        list.build(&meshes, kind, |_| 0, &slots, DrawLimits::NONE);
        let draws = |variant: SurfaceVariant| -> Vec<(u32, u32, u32)> {
            list.commands[format_index(PositionFormat::Unorm16)][variant.index()]
                .iter()
                .map(|command| (command.slot, command.first_vertex, command.foliage))
                .collect()
        };
        assert_eq!(draws(SurfaceVariant::foliage(Coverage::Opaque)), [(0, 0, 0), (1, 0, 0)]);
        assert_eq!(draws(SurfaceVariant::foliage(Coverage::AlphaTest)), [(0, 0, 0), (1, 0, 0), (2, 4, 4)]);
        assert_eq!(draws(SurfaceVariant::environment(Coverage::Opaque)), [(3, 8, 0)]);
        assert_eq!(list.foliage_instances, 3, "two trees and the grass");
        assert_eq!(list.outlines(), 0, "foliage draws no hull");
        slots.apply(&deltas(&[], &[1]));
        list.build(&meshes, kind, |_| 0, &slots, DrawLimits::NONE);
        assert_eq!(list.foliage_instances, 2);
    }

    #[test]
    fn id_hasher_spreads_entity_like_ids() {
        use std::hash::BuildHasher;
        let build = BuildHasherDefault::<IdHasher>::default();
        // Consecutive indices at one generation must differ in the bits hashbrown buckets by
        // (low) and tags with (top 7).
        let hashes: Vec<u64> = (0..64u64).map(|index| build.hash_one(InstanceId(1 << 32 | index))).collect();
        let low: std::collections::BTreeSet<_> = hashes.iter().map(|h| h & 63).collect();
        let top: std::collections::BTreeSet<_> = hashes.iter().map(|h| h >> 57).collect();
        assert_eq!(low.len(), 64);
        assert!(top.len() > 32, "top bits are mixed: {} distinct", top.len());
    }
}
