//! Compute skinning and morph targets (spec §5.12 "Skinning and morph targets", M1 R2).
//!
//! Every instance of a skinned or morphed mesh (a *deformed* instance: the engine's characters)
//! owns output streams in one shared buffer, which every pass draws it from instead of the
//! mesh's cooked streams: f32 positions (slot 1, drawn through the f32 pipelines with an
//! identity dequantization) and [`VertexShading`](sapphire_assets::mesh::VertexShading) normals
//! (slot 2). The surface stream (slot 3) stays the mesh's, shared by all its instances. A
//! static mesh never comes near any of this.
//!
//! # Poses
//!
//! - A packet's [`SkinnedInstance`](crate::SkinnedInstance)s are new poses. `prepare` keeps each
//!   instance's latest one, converted to the GPU layout (palette matrices as three rows of a 3×4
//!   matrix, weights dense per target), until a frame that runs takes it; several packets prepared
//!   before a record leave only the last pose. A record takes the poses and which half each
//!   instance draws from at once, since its passes draw from them, and a graph that never ran gives
//!   them back ([`Skinning::frame_lost`]), so what the frame would have skinned the next one does.
//! - A frame skins only the instances posed since the last recorded frame, plus new ones, which
//!   start in their bind pose with every weight 0. An instance that holds still (hitstop,
//!   pause) keeps its outputs and costs nothing.
//! - Only the LOD prefix being drawn is skinned (`MeshRecord::lod_vertices`): the prefix of the
//!   finest level any view draws the instance at that frame (M5 D5, `DrawnBy::finest`), which
//!   holds every coarser level's vertices. A morph's deltas are grouped by vertex, so a prefix
//!   reads only its own vertices' deltas; the cook keeps every vertex a target moves at every
//!   level, so a coarser face still makes its expressions.
//!
//! # A prefix that grows (M5 D5)
//!
//! The vertices past what an instance's outputs hold were skinned for an older pose, or never. So
//! whenever a pose is skinned short of the whole mesh, a copy of it is kept ([`Held`], as for an
//! instance no view draws), and the frame its prefix grows skins that copy again over the new
//! prefix: with a new pose, positions alone into the half its previous positions are read from,
//! as D3's return does, so its velocity is the same bit for bit as if it had never been coarser;
//! without one, whole, drawn still. A prefix that shrinks skins less and keeps the rest.
//!
//! # Only what some view draws (M5 D3)
//!
//! A record skins only the instances some view draws that frame: the main view or the prepasses,
//! an inset, a shadow cascade or a character map drawn that frame (`view_cull`'s verdicts and the
//! shadow plan, [`Skinning::begin_record`]'s `drawn`). An instance no view draws takes its pose as
//! if it were skinned, without a job: its published bounds move on as they would (so lights, hull
//! cutoffs and shadows plan as before), and the pose is kept ([`Held`]). The frame it is drawn
//! again skins that kept pose too, positions alone, into the half the last drawn pose would be in,
//! and the new pose (if one came) into the other: its previous positions are exactly what they
//! would have been had no view ever left it out, so its velocity, and temporal AA's history, are
//! the same bit for bit (a re-entry writing zero motion instead would ghost under TAA, the
//! survey's risk). Without a new pose it skins the kept one alone and draws still, as it would
//! have. The kept pose is two copies, so a frame that never runs gives the older back.
//!
//! # Velocity
//!
//! Each instance's positions are double-buffered: a frame that skins it writes the half that
//! doesn't hold the last drawn pose, so the scene prepass reads both, this frame's and the last
//! drawn one, and the velocity of a deforming vertex costs one more 12-byte vertex fetch.
//! Re-skinning the previous pose from last frame's palette (the alternative) would read the
//! bind pose, influences, palette and every morph delta a second time, and would need last
//! frame's morph weights too; the second half costs 12 bytes a vertex of memory instead. A frame
//! that doesn't skin an instance draws it with no motion: previous and current are the same
//! half.
//!
//! # One dispatch
//!
//! All of a frame's instances are skinned by one dispatch rather than one each. The outputs are
//! one read-write storage buffer, and wgpu fences every dispatch that writes one against the
//! next, so per-instance dispatches would run one after another, each draining the GPU; small
//! instances (distant LODs, props) would leave it mostly idle. Each instance takes a run of whole
//! 64-thread workgroups instead, and the shader finds its instance's job by binary search per
//! workgroup. Per-frame data (jobs, palettes, weights) is one storage buffer written through the
//! staging belt, so the pass binds three storage buffers in all (budget: crate docs).
//!
//! # Outline normals (M1 C4)
//!
//! Meshes store the outline normal in the tangent frame of the shading normal, a frame derived
//! from the normal alone (`sapphire_assets::mesh::outline_frame`), and the outputs do the same
//! with the deformed normal, so every pass decodes static and deformed vertices alike. The frame
//! turns about the normal as the normal moves, so the pass carries the outline normal across
//! itself: decoded to object space, turned by the rotation that takes the bind normal to the
//! morphed one (it follows the morphed surface), transformed by the blended matrix with the
//! normal, and stored in the output normal's frame. Transforming the outline normal by the same
//! matrix, rather than rebuilding it from the deformed normal's frame, keeps the hull closed where
//! linear blending isn't a rotation (a bent joint): a hard edge's split vertices share one outline
//! normal and one matrix, so they get one result.
//!
//! # Later milestones
//!
//! - Joints with non-uniform scale skew normals slightly, since normals take the blended
//!   linear part (renormalized), as most engines do. Squash-and-stretch rigs that need exact
//!   normals would add a cofactor matrix per palette entry.
//! - A morph target that bends a hard edge turns each split vertex's outline normal with its own
//!   normal, so the hull can open there by the bend's angle × the outline's width. Character
//!   morphs (faces) move smooth surfaces, whose split vertices (UV seams) share a normal; if
//!   hard-edged morphs need it, the cooker can bake outline-normal deltas per target.
//! - A culled instance's pose still rides the frame's upload when every pose fits (the palettes are
//!   uploaded whole); trimming them to the skinned ones is a follow-up if upload bandwidth shows.
//! - GPU-driven draws: the surface stream lives with the mesh and positions with the instance,
//!   so multi-draw-indirect needs vertex pulling or a per-instance surface copy for these.

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use glam::Affine3A;
use sapphire_assets::mesh::{MAX_INFLUENCES, PositionFormat};
use sapphire_rhi::wgpu;

use crate::bounds::posed_bounds;
use crate::buffer::{self, GrowableBuffer, RangeAllocator};
use crate::mesh_pool::{DeformSource, MeshPool, MeshRecord};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::scene::InstanceSlots;
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};
use crate::{FramePacket, MeshHandle};

/// Threads per workgroup (`SKINNING_WORKGROUP` in `shaders/skinning.wgsl`): one vertex each.
pub(crate) const WORKGROUP_SIZE: u32 = 64;

/// Words of output per vertex: two halves of f32 positions and the two shading words.
const OUTPUT_WORDS: u32 = 8;
const OUTPUT_VERTEX_BYTES: u64 = OUTPUT_WORDS as u64 * 4;

/// Bits of [`Job::flags`] (`FLAG_*` in `shaders/skinning.wgsl`).
pub(crate) mod flags {
    pub const FLOAT_POSITIONS: u32 = 1;
    pub const SKIN: u32 = 2;
    pub const WIDE_INFLUENCES: u32 = 4;
    pub const MORPHS: u32 = 8;
    /// Positions alone (M5 D3): the kept pose an instance drawn again was last given, into the
    /// half its previous positions are read from, while its new pose writes the shading.
    pub const POSITIONS_ONLY: u32 = 16;
}

/// One palette matrix as the shader reads it: the rows of a 3×4 affine matrix. 48 bytes.
type PaletteRows = [[f32; 4]; 3];

/// Skinning counters from the last prepared frame (rule R9). The skinning pass's GPU time is
/// the frame graph's, as `skinning` in [`GpuTimings`](crate::graph::GpuTimings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkinningStats {
    /// Skinned or morphed instances in the scene.
    pub instances: u32,
    /// Instances the next recorded frame skins: those posed since the last one, and new ones.
    pub skinned: u32,
    /// Vertices those instances skin: each one's drawn LOD prefix (M5 D5), and the prefixes of
    /// kept poses skinned again, positions alone, for a return or a prefix that grew.
    pub vertices: u32,
    /// Joints those poses move: their palettes' matrices, every posed instance's (M5 B4). A morph's
    /// weights alone move none.
    pub joints: u32,
    /// Palette bytes those poses upload, 48 per matrix.
    pub palette_bytes: u32,
    /// Bytes of output streams in use, 32 per vertex: positions twice (for velocity) and
    /// normals.
    pub output_bytes: u64,
    /// Poses in the last packet that were ignored: for an instance without a skinned or morphed
    /// mesh, with a palette of the wrong length, not finite, or whose derived bounds overflow.
    pub ignored_poses: u32,
    /// Skinned or morphed instances that don't draw because their outputs don't fit: the output
    /// buffer is bound whole as storage, so it is capped at a storage binding (128 MiB on the
    /// device floor, about 4 million vertices across all instances). They get outputs once room
    /// frees up.
    pub unplaced: u32,
    /// Poses the last recorded frame left for the next (review RA-004): its jobs, palettes and
    /// weights are one storage binding too, and these would have passed its limit (about 2 800
    /// poses of 1 000 joints on the device floor). Their instances keep drawing their last pose,
    /// or nothing before their first or while waiting for a held pose or longer prefix.
    pub deferred_poses: u32,
    /// Skinned instances exposing conservative posed bounds beyond their mesh's cooked bounds
    /// (M2 N4; shadow maps, hull cutoffs and lights follow). Before admission these cover both
    /// last drawn and pending geometry; a successfully executed shrink commits next prepare.
    pub past_bounds: u32,
    /// Skinned instances drawn past their first level of detail in every view that draws them (M5
    /// C11): those [`CharacterDetail::ByError`](crate::CharacterDetail::ByError) left coarser, so each
    /// skins only a level's prefix. Counted at the record; a frame not recorded counts none.
    pub coarser: u32,
    /// Of [`Self::skinned`], the instances skinned with a new pose that is their last pose again (M6
    /// B8): every joint's matrix and every morph weight as it was, so a skin of the whole instance
    /// did its work again for nothing. What a level of an instance's appearance, skinned less often,
    /// would save. Each joint's matrix and the dense weights are told by a 64-bit hash of their bits
    /// (`fingerprint`), so a pose that differs is counted the same only on a collision. A morphed
    /// mesh with no skin counts when its weights are the same. Counted at the record, as
    /// [`Self::coarser`] is; counting changes nothing the pass skins or draws.
    pub same_pose: u32,
    /// The vertices those instances skin that their outputs held at the last pose: all of theirs,
    /// short of a prefix that grew (M5 D5), whose new vertices that pose never had.
    pub same_pose_vertices: u32,
    /// Of the vertices instances skinned with a new pose skin, those whose output can't have changed
    /// since that instance's last pose (M6 B8), whatever its other vertices did: every joint they
    /// follow kept its matrix and, if a morph target moves them, every weight is as it was. A
    /// breathing body's legs while only its arms move, say; never a talking face's mouth. What blocks
    /// of a mesh skinned only when their joints or weights move would save. Read from each mesh's sets
    /// of joints (`JointSets`), over what its outputs held at the last pose, as
    /// [`Self::same_pose_vertices`] is; an instance [`Self::same_pose`] counts counts all those here.
    pub still_vertices: u32,
    /// The instances with any of those vertices.
    pub still_instances: u32,
}

/// What a pose skinned again kept of the last (M6 B8), from [`JointSets::stillness`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stillness {
    /// Every joint and weight as it was: the same pose.
    same: bool,
    /// The vertices of the level skinned whose joints, and weights if morphed, held.
    vertices: u32,
}

/// The sets of joints a deformable mesh's vertices follow (M6 B8): each distinct set of palette entries
/// some vertex weighs above 0, apart for the vertices a morph target moves and those none does, and per
/// level of detail how many of that level's vertices are in each. Read once at upload, so a frame counts
/// the vertices whose joints held set by set, never vertex by vertex, and only when some joints held and
/// some didn't. A morphed mesh with no skin has one set or two with no joints.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct JointSets {
    /// Each set's palette entries, sorted, the sets one after another.
    joints: Vec<u16>,
    /// Per set: where its entries end in [`Self::joints`].
    ends: Vec<u32>,
    /// Per set: a morph target moves its vertices.
    morphed: Vec<bool>,
    /// Per set, per level: its vertices in that level's prefix, [`Self::levels`] to a set.
    vertices: Vec<u32>,
    /// Per level: the vertices of its prefix, and of those the morphed ones.
    totals: Vec<u32>,
    morphed_totals: Vec<u32>,
    levels: usize,
}

impl JointSets {
    /// `mesh`'s sets, counted over each of `lod_vertices`' prefixes: none for a mesh with neither a skin
    /// nor morph targets.
    pub(crate) fn of_mesh(mesh: &sapphire_assets::mesh::ArchivedMesh, lod_vertices: &[u32]) -> Self {
        if mesh.skin.is_none() && mesh.morph_targets.is_empty() {
            return Self::default();
        }
        let levels = lod_vertices.len();
        let vertex_count = mesh.streams.len();
        let mut sets =
            Self { levels, totals: vec![0; levels], morphed_totals: vec![0; levels], ..Self::default() };
        let mut morphed = vec![false; vertex_count];
        for target in mesh.morph_targets.iter() {
            let first = target.first_delta.to_native() as usize;
            let deltas = &mesh.morph_deltas[first..first + target.delta_count.to_native() as usize];
            for delta in deltas {
                if let Some(vertex) = morphed.get_mut(delta.vertex() as usize) {
                    *vertex = true;
                }
            }
        }
        // A set's entries padded with `u16::MAX`, so finding one allocates nothing.
        type Key = ([u16; MAX_INFLUENCES], bool);
        let mut found = std::collections::HashMap::<Key, usize>::new();
        for (vertex, &morphed) in morphed.iter().enumerate() {
            let mut joints = [u16::MAX; MAX_INFLUENCES];
            let mut len = 0;
            if let Some(skin) = mesh.skin.as_ref() {
                let Some(influence) = skin.influences.get(vertex) else { continue };
                for (&joint, &weight) in influence.binds.iter().zip(&influence.weights) {
                    if weight > 0 && !joints[..len].contains(&joint) {
                        joints[len] = joint;
                        len += 1;
                    }
                }
                joints[..len].sort_unstable();
            }
            let set = *found.entry((joints, morphed)).or_insert_with(|| {
                sets.joints.extend_from_slice(&joints[..len]);
                sets.ends.push(sets.joints.len() as u32);
                sets.morphed.push(morphed);
                sets.vertices.resize(sets.vertices.len() + levels, 0);
                sets.ends.len() - 1
            });
            for (level, &prefix) in lod_vertices.iter().enumerate() {
                if (vertex as u32) < prefix {
                    sets.vertices[set * levels + level] += 1;
                    sets.totals[level] += 1;
                    sets.morphed_totals[level] += u32::from(morphed);
                }
            }
        }
        sets
    }

    /// What a pose kept of the last, over `level`'s prefix (the coarsest's past the levels it has, as
    /// [`prefix`] reads): `taken` and `posed` are the two poses' joint fingerprints, and `weights_held`
    /// says whether their morph weights are the same. One pass over the joints settles it when none
    /// held, or all; only when some did and some didn't does it walk the sets. Allocates nothing.
    fn stillness(&self, level: u8, taken: &[u64], posed: &[u64], weights_held: bool) -> Stillness {
        let (mut any, mut all) = (false, true);
        for (taken, posed) in taken.iter().zip(posed) {
            let held = taken == posed;
            (any, all) = (any | held, all & held);
        }
        let same = all && weights_held;
        let Some(last) = self.levels.checked_sub(1) else { return Stillness { same, vertices: 0 } };
        let level = usize::from(level).min(last);
        let moved_by_weights = if weights_held { 0 } else { self.morphed_totals[level] };
        let vertices = if all {
            self.totals[level] - moved_by_weights
        } else if !any {
            // A skinned vertex follows at least one joint: its weights sum to 1.
            0
        } else {
            let mut start = 0;
            let mut count = 0;
            for (set, &end) in self.ends.iter().enumerate() {
                let end = end as usize;
                let joints_held = self.joints[start..end]
                    .iter()
                    .all(|&joint| taken.get(usize::from(joint)) == posed.get(usize::from(joint)));
                if joints_held && (weights_held || !self.morphed[set]) {
                    count += self.vertices[set * self.levels + level];
                }
                start = end;
            }
            count
        };
        Stillness { same, vertices }
    }
}

/// One instance's work in the frame's dispatch (WGSL `Job` in `shaders/skinning.wgsl`, read as
/// five 16-byte rows). Offsets are in words, palettes in rows.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Job {
    pub first_workgroup: u32,
    pub vertex_count: u32,
    pub flags: u32,
    pub palette: u32,
    pub positions: u32,
    pub shading: u32,
    pub influences: u32,
    pub morph_offsets: u32,
    pub morph_deltas: u32,
    pub weights: u32,
    pub out_positions: u32,
    pub out_shading: u32,
    /// xyz; w unused.
    pub position_offset: [f32; 4],
    pub position_scale: [f32; 4],
}

/// Rows of 16 bytes per [`Job`] (`JOB_ROWS`).
pub(crate) const JOB_ROWS: u32 = (size_of::<Job>() / 16) as u32;

/// Where a deformed instance's streams are this frame, in bytes into the output buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct InstanceOutputs {
    pub positions: u64,
    /// The positions it was last drawn with: `positions` unless it was skinned this frame.
    pub previous: u64,
    pub shading: u64,
}

/// A deformed instance's state.
#[derive(Clone, Copy, Debug)]
struct Deformed {
    mesh: MeshHandle,
    /// Its outputs' first vertex in the output buffer, in [`OUTPUT_WORDS`] units.
    first: u32,
    /// Vertices its outputs hold: the whole mesh, so any LOD fits.
    vertex_count: u32,
    /// Palette matrices and morph targets of its mesh, which its pending pose has room for.
    palette_len: u32,
    morph_targets: u32,
    /// Which half of its positions holds the current pose.
    current: u32,
    /// The vertices its outputs hold of their pose: the prefix last skinned (M5 D5), and its
    /// previous positions as far, where it moved. 0 before its first skin.
    prefix: u32,
    /// Its outputs hold a pose a frame was drawn with.
    drawn: bool,
    /// Skinned in this recorded frame, after an earlier one drew it: its last drawn positions
    /// are in the other half.
    moved: bool,
    /// The view needs a held pose or a longer prefix that did not fit this frame.
    deferred_return: bool,
    /// The skin the next recorded frame applies.
    pending: Option<Pending>,
    /// The last skin a record took from it, skinned or kept, was a pose (M6 B8): not the bind pose,
    /// and not before any.
    taken_pose: bool,
    /// Which of its two copies of [`Skin::joint_hashes`] and of [`Self::weight_hashes`] holds that
    /// pose's: the other holds the pending pose's.
    joints_taken: usize,
    /// Two copies of a 64-bit hash of a pose's dense morph weights (M6 B8), as for its joints.
    weight_hashes: [u64; 2],
    /// Bounds of the last pose whose graph ran, and of the next pending pose. Preparation
    /// exposes their union until admission is known, so a deferred shrink cannot cull old geometry.
    drawn_bounds: Option<crate::bounds::Sphere>,
    pending_bounds: Option<crate::bounds::Sphere>,
}

impl Deformed {
    /// Its mesh's skinning data, if the mesh is still the shape its outputs and pending pose were
    /// made for. `Renderer::update_mesh` between `prepare` and `record` changes a mesh's record
    /// under a state only the next `prepare` starts over: until then the instance skins nothing,
    /// so it neither finds no skinning data nor writes past its outputs, over a neighbour's.
    fn source<'r>(&self, records: &'r [MeshRecord]) -> Option<&'r DeformSource> {
        records[self.mesh.index()].deform().filter(|source| {
            (source.vertex_count, source.palette_len(), source.morph_targets())
                == (self.vertex_count, self.palette_len, self.morph_targets)
        })
    }

    fn outputs(&self) -> InstanceOutputs {
        let base = u64::from(self.first) * OUTPUT_VERTEX_BYTES;
        let half = u64::from(self.vertex_count) * 12;
        let positions = base + u64::from(self.current) * half;
        let previous = if self.moved { base + u64::from(self.current ^ 1) * half } else { positions };
        InstanceOutputs { positions, previous, shading: base + 2 * half }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pending {
    /// The bind pose, with every weight 0: a new instance that hasn't been posed.
    Rest,
    /// A pose: its palette starts at `palette` of `Skinning::palettes`, its dense weights at
    /// `weights` of `Skinning::weights`, and `morphs` says whether any is non-zero.
    Pose { palette: u32, weights: u32, morphs: bool },
}

/// What a recorded frame took from an instance it skins, or from one no view drew (M5 D3), to give
/// back if it never runs.
#[derive(Clone, Copy, Debug)]
struct Taken {
    slot: u32,
    /// The pending skin it took, if any: none for a kept pose skinned alone.
    pending: Option<Pending>,
    /// [`Deformed::drawn`] before.
    drawn: bool,
    bounds: Option<crate::bounds::Sphere>,
    /// No view drew it: its pose went into its [`Held`] copy, with no job.
    kept: bool,
    /// [`Held::active`] before.
    held: bool,
    /// [`Deformed::prefix`] before.
    prefix: u32,
    /// Its skinned pose went into its [`Held`] copy, for a prefix that grows (M5 D5); and
    /// [`Held::drawn`] before.
    copied: bool,
    held_drawn: bool,
    /// [`Deformed::taken_pose`] and [`Deformed::joints_taken`] before.
    taken_pose: bool,
    joints_taken: usize,
}

/// The pose a deformed instance no view drew last took (M5 D3; see the module docs): two copies,
/// so a frame that never runs gives the older back.
#[derive(Debug, Default)]
struct Held {
    /// Per copy: its palette rows and dense weights.
    rows: [Vec<PaletteRows>; 2],
    weights: [Vec<f32>; 2],
    /// Per copy: whether it is the bind pose, and whether any weight is non-zero.
    rest: [bool; 2],
    morphs: [bool; 2],
    /// The copy holding the latest.
    current: usize,
    /// The latest copy is a pose the instance's outputs don't hold yet: the frame it is drawn
    /// again skins it.
    active: bool,
    /// The latest copy is the pose the instance's outputs hold, skinned short of the whole mesh
    /// (M5 D5): what a prefix that grows skins again.
    drawn: bool,
}

impl Held {
    /// Writes `pending` (its palette and weights in `palettes` and `weights`, sized by `source`)
    /// into the copy that isn't the latest, and makes it the latest.
    fn keep(&mut self, pending: Pending, source: &DeformSource, palettes: &[PaletteRows], weights: &[f32]) {
        let copy = self.current ^ 1;
        self.rows[copy].clear();
        self.weights[copy].clear();
        match pending {
            Pending::Rest => (self.rest[copy], self.morphs[copy]) = (true, false),
            Pending::Pose { palette, weights: first, morphs } => {
                let (len, targets) = (source.palette_len() as usize, source.morph_targets() as usize);
                self.rows[copy].extend_from_slice(&palettes[palette as usize..][..len]);
                self.weights[copy].extend_from_slice(&weights[first as usize..][..targets]);
                (self.rest[copy], self.morphs[copy]) = (false, morphs);
            }
        }
        self.current = copy;
    }
}

/// The vertices an instance of `record` skins for `level`: that level's prefix, the coarsest's
/// past the levels it has.
fn prefix(record: &MeshRecord, level: u8) -> u32 {
    let vertices = &record.lod_vertices;
    vertices.get(usize::from(level)).or(vertices.last()).copied().unwrap_or(0)
}

/// All pose storage belongs to its scene slot, even when the mesh changes. Otherwise replacing
/// a big skin could leave its large allocations with a different, smaller one every time.
#[derive(Debug, Default)]
struct Skin {
    state: Option<Deformed>,
    held: Held,
    /// A fingerprint per joint of the last pose and the pending one (M6 B8).
    joint_hashes: [Vec<u64>; 2],
    /// Scratch for [`Skins::retain_once`].
    seen: bool,
}

/// A character can follow thousands of static instances. Allocate a page on its first skin
/// and reuse it for the renderer's lifetime. Four slots match a small cast's initial capacity.
const PAGE: usize = 4;

#[derive(Debug, Default)]
struct Skins {
    pages: Vec<Option<Box<[Skin; PAGE]>>>,
}

impl Skins {
    fn get(&self, slot: u32) -> Option<&Deformed> {
        let slot = slot as usize;
        self.pages.get(slot / PAGE)?.as_ref()?[slot % PAGE].state.as_ref()
    }

    fn slot_mut(&mut self, slot: u32) -> Option<&mut Skin> {
        let slot = slot as usize;
        Some(&mut self.pages.get_mut(slot / PAGE)?.as_mut()?[slot % PAGE])
    }

    fn state_mut(&mut self, slot: u32) -> Option<&mut Deformed> {
        self.slot_mut(slot)?.state.as_mut()
    }

    fn insert(&mut self, slot: u32, state: Deformed) {
        let slot = slot as usize;
        let index = slot / PAGE;
        if self.pages.len() <= index {
            self.pages.resize_with(index + 1, || None);
        }
        let page = self.pages[index].get_or_insert_with(Box::default);
        let skin = &mut page[slot % PAGE];
        debug_assert!(skin.state.is_none());
        skin.state = Some(state);
        for copy in &mut skin.joint_hashes {
            copy.clear();
            copy.resize(state.palette_len as usize, 0);
        }
    }

    fn remove(&mut self, slot: u32) -> Option<Deformed> {
        let skin = self.slot_mut(slot)?;
        let state = skin.state.take()?;
        (skin.held.active, skin.held.drawn) = (false, false);
        Some(state)
    }

    /// Visit each live skin once in queue order, skipping stale and repeated slots without
    /// allocating a scene-sized bitmap.
    fn retain_once(&mut self, queue: &mut Vec<u32>, mut keep: impl FnMut(u32, &mut Deformed) -> bool) {
        for &slot in queue.iter() {
            if let Some(skin) = self.slot_mut(slot) {
                skin.seen = false;
            }
        }
        queue.retain(|&slot| {
            let Some(Skin { state: Some(state), seen, .. }) = self.slot_mut(slot) else { return false };
            !std::mem::replace(seen, true) && keep(slot, state)
        });
    }
}

/// The deformed instances, their output buffer and the skinning pass.
#[derive(Debug)]
pub(crate) struct Skinning {
    /// Created with the first skinned or morphed mesh, so apps without any never compile it.
    pass: Option<SkinningPipeline>,
    instances: Skins,
    /// Slots with a deformed instance.
    live: Vec<u32>,
    /// The recorded frame's kept poses being skinned again: their palettes and weights, uploaded
    /// after the frame's own.
    held_rows: Vec<PaletteRows>,
    held_weights: Vec<f32>,
    /// Slots that took a pending skin since the last record; may repeat or be stale. Those a
    /// record left waiting come first.
    queued: Vec<u32>,
    /// Scratch for the slots a record leaves waiting.
    waiting: Vec<u32>,
    /// Pending poses' palettes and weights, kept until the frame that uploads them has run.
    palettes: Vec<PaletteRows>,
    weights: Vec<f32>,
    /// The palettes and weights the recorded frame uploads: the first of each. The rest are the
    /// poses it left waiting.
    uploaded: (usize, usize),
    /// Admission repacked the pending arrays. Offscreen poses can then be recovered
    /// from their held copies only.
    repacked: bool,
    /// Poses the last record left waiting ([`SkinningStats::deferred_poses`]).
    deferred: u32,
    /// Poses were left waiting and logged: once.
    warned: bool,
    /// The last record took the pending skins: the next prepare starts afresh.
    recorded: bool,
    /// The recorded frame's jobs, in dispatch order.
    jobs: Vec<Job>,
    /// What each job took, in the same order.
    taken: Vec<Taken>,
    workgroups: u32,
    outputs: GrowableBuffer,
    ranges: RangeAllocator,
    /// Slots of instances whose outputs didn't fit (see [`SkinningStats::unplaced`]).
    unplaced: Vec<u32>,
    /// Header, jobs, palettes and weights of the recorded frame.
    frame: GrowableBuffer,
    bind_group: Option<wgpu::BindGroup>,
    /// A buffer the bind group holds was replaced.
    stale: bool,
    stats: SkinningStats,
}

#[derive(Debug)]
struct SkinningPipeline {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::ComputePipeline,
}

/// The pass's pipeline and layouts, as a warm-up built them ([`Skinning::warm`]).
#[derive(Debug)]
pub(crate) struct SkinningPass(SkinningPipeline);

impl Skinning {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let limits = device.limits();
        let max_storage = limits.max_storage_buffer_binding_size.min(limits.max_buffer_size);
        Self {
            pass: None,
            instances: Skins::default(),
            live: Vec::new(),
            queued: Vec::new(),
            waiting: Vec::new(),
            palettes: Vec::new(),
            weights: Vec::new(),
            uploaded: (0, 0),
            repacked: false,
            deferred: 0,
            warned: false,
            recorded: false,
            jobs: Vec::new(),
            taken: Vec::new(),
            held_rows: Vec::new(),
            held_weights: Vec::new(),
            workgroups: 0,
            // Written by the pass, drawn as vertex data, and bound whole as storage. Empty until
            // the first deformed instance.
            outputs: GrowableBuffer::new(
                device,
                "skinning outputs",
                wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::VERTEX,
                0,
                max_storage,
            ),
            ranges: RangeAllocator::default(),
            unplaced: Vec::new(),
            frame: GrowableBuffer::new(device, "skinning frame", wgpu::BufferUsages::STORAGE, 0, max_storage),
            bind_group: None,
            stale: true,
            stats: SkinningStats::default(),
        }
    }

    /// Builds the pass's pipeline from `sources`, unless it exists: for the first skinned or
    /// morphed mesh.
    pub(crate) fn enable(&mut self, device: &wgpu::Device, builds: &PipelineBuilds, sources: &ShaderSources) {
        if self.pass.is_none() {
            self.pass = Some(SkinningPipeline::new(device, builds, sources));
        }
    }

    /// A warm-up's step (`warm_up`): what [`Self::enable`] builds, for [`Self::adopt`]. `None` once built.
    pub(crate) fn warm(&self, device: &wgpu::Device, builds: &PipelineBuilds) -> Option<Step<SkinningPass>> {
        if self.pass.is_some() {
            return None;
        }
        let (device, builds) = (device.clone(), builds.clone());
        Some(Box::new(move |sources, _| SkinningPass(SkinningPipeline::new(&device, &builds, sources))))
    }

    /// Takes in what a warm-up built, unless the pass was made meanwhile.
    pub(crate) fn adopt(&mut self, pass: SkinningPass) {
        self.pass.get_or_insert(pass.0);
    }

    /// The pass's pipeline, to build from new sources instead (off the frame thread:
    /// `shader_builds`), if it was built, for [`Self::set_pipeline`] (shader hot reload). Its bind
    /// group layout is the old one's, so the bind group stays.
    pub(crate) fn rebuild(
        &self,
        device: &wgpu::Device,
        builds: &PipelineBuilds,
    ) -> Option<Step<wgpu::ComputePipeline>> {
        let layout = self.pass.as_ref()?.pipeline_layout.clone();
        let (device, builds) = (device.clone(), builds.clone());
        Some(Box::new(move |sources, _| SkinningPipeline::pipeline(&device, &layout, &builds, sources)))
    }

    /// Whether the pass's pipeline is built: with the first skinned or morphed mesh.
    pub(crate) fn built(&self) -> bool {
        self.pass.is_some()
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: wgpu::ComputePipeline) {
        if let Some(pass) = &mut self.pass {
            pass.pipeline = pipeline;
        }
    }

    /// The mesh pool's deformable buffer was replaced.
    pub(crate) fn sources_moved(&mut self) {
        self.stale = true;
        self.bind_group = None;
    }

    /// Follows the scene's instance changes (`slots` has the packet's deltas applied) and
    /// keeps the packet's poses for the next recorded frame.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        packet: &FramePacket,
        slots: &mut InstanceSlots,
        meshes: &[MeshRecord],
    ) {
        profiling::scope!("Skinning::prepare");
        let recorded = std::mem::take(&mut self.recorded);
        if recorded {
            // What the recorded frame uploaded goes: everything, unless it left poses waiting,
            // whose palettes and weights follow (review RA-004) and move to the front.
            let (palettes, weights) = std::mem::take(&mut self.uploaded);
            self.palettes.drain(..palettes);
            self.weights.drain(..weights);
            for &slot in &self.queued {
                if let Some(state) = self.instances.state_mut(slot)
                    && let Some(Pending::Pose { palette, weights: first, .. }) = &mut state.pending
                {
                    *palette -= palettes as u32;
                    *first -= weights as u32;
                }
            }
        }
        for &slot in slots.freed() {
            self.remove(slot);
        }
        for &slot in slots.meshed() {
            self.remove(slot);
            let mesh = slots.mesh(slot).expect("a slot just given a mesh is live");
            if let Some(source) = meshes.get(mesh.index()).and_then(MeshRecord::deform) {
                self.add(device, queue, slot, mesh, source, false);
            }
        }
        // Instances that didn't fit try again: others may have freed room. Rare, so the list is
        // simply rebuilt.
        for slot in std::mem::take(&mut self.unplaced) {
            let mesh = slots.mesh(slot).expect("unplaced slots are live");
            let source = meshes[mesh.index()].deform().expect("unplaced instances have deformable meshes");
            self.add(device, queue, slot, mesh, source, true);
        }
        if recorded {
            for taken in &self.taken {
                // Removed/remeshed/reused slots have just lost their old state. A new state
                // has never drawn, even if it happens to name the same mesh in the same slot.
                if let Some(state) = self.instances.state_mut(taken.slot)
                    && state.drawn
                {
                    state.drawn_bounds = taken.bounds;
                    let bounds = if state.pending.is_some() {
                        let cooked = meshes[state.mesh.index()].bounds;
                        pending_pose_bounds(cooked, state.drawn_bounds, state.pending_bounds)
                    } else {
                        taken.bounds
                    };
                    slots.set_posed(taken.slot, bounds);
                }
            }
        }
        // A stream of viewless prepares can remove and replace skins indefinitely
        // without a record to drain their queued palettes.
        if self.queued.len() > self.live.len() * 2 {
            self.prune_removed();
        }
        let mut ignored = 0;
        for skinned in &packet.skinned {
            if !self.pose(packet, skinned, slots, meshes) {
                ignored += 1;
            }
        }

        let (mut skinned, mut vertices, mut joints, mut past_bounds) = (0, 0, 0, 0);
        for &slot in &self.live {
            past_bounds += u32::from(slots.posed(slot).is_some());
            let state = self.instances.get(slot).expect("live slots are deformed");
            let Some(pending) = state.pending else { continue };
            let record = &meshes[state.mesh.index()];
            skinned += 1;
            // The prefix it holds, until the record knows the one its views draw (M5 D5).
            vertices += if state.prefix > 0 { state.prefix } else { prefix(record, 0) };
            if let Pending::Pose { .. } = pending {
                let source = record.deform().expect("deformed instances have deformable meshes");
                joints += source.palette_len();
            }
        }
        self.stats = SkinningStats {
            instances: self.live.len() as u32,
            skinned,
            vertices,
            joints,
            palette_bytes: joints * size_of::<PaletteRows>() as u32,
            output_bytes: u64::from(self.ranges.end()) * OUTPUT_VERTEX_BYTES,
            ignored_poses: ignored,
            unplaced: self.unplaced.len() as u32,
            deferred_poses: self.deferred,
            past_bounds,
            coarser: 0,
            same_pose: 0,
            same_pose_vertices: 0,
            still_vertices: 0,
            still_instances: 0,
        };
    }

    /// Gives the instance in `slot` output streams for `source`'s vertices, starting in its bind
    /// pose, if they fit; otherwise lists it as unplaced (warning unless it is a `retry`).
    fn add(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        slot: u32,
        mesh: MeshHandle,
        source: &DeformSource,
        retry: bool,
    ) {
        let vertex_count = source.vertex_count;
        // Outputs written so far are kept: they hold other instances' last drawn poses.
        let used = u64::from(self.ranges.end()) * OUTPUT_VERTEX_BYTES;
        let first = self.ranges.allocate(vertex_count);
        let needed = u64::from(self.ranges.end()) * OUTPUT_VERTEX_BYTES;
        if needed > self.outputs.max_size() {
            self.ranges.free(first, vertex_count);
            self.unplaced.push(slot);
            if !retry {
                tracing::warn!(
                    target: crate::LOG_TARGET,
                    slot,
                    vertex_count,
                    limit = self.outputs.max_size(),
                    "skinning outputs are full: the instance won't draw until room frees up"
                );
            }
            return;
        }
        self.stale |= self.outputs.reserve(device, queue, needed, used);
        let state = Deformed {
            mesh,
            first,
            vertex_count,
            palette_len: source.palette_len(),
            morph_targets: source.morph_targets(),
            current: 0,
            prefix: 0,
            drawn: false,
            moved: false,
            deferred_return: false,
            pending: Some(Pending::Rest),
            taken_pose: false,
            joints_taken: 0,
            weight_hashes: [0; 2],
            drawn_bounds: None,
            pending_bounds: None,
        };
        self.instances.insert(slot, state);
        self.live.push(slot);
        self.queued.push(slot);
    }

    /// Frees the outputs of the instance in `slot`, if it has any.
    fn remove(&mut self, slot: u32) {
        self.unplaced.retain(|&unplaced| unplaced != slot);
        let Some(state) = self.instances.remove(slot) else { return };
        self.ranges.free(state.first, state.vertex_count);
        let index = self.live.iter().position(|&live| live == slot).expect("deformed slots are live");
        self.live.swap_remove(index);
    }

    /// Discard stale queue entries without changing surviving poses' order.
    fn prune_removed(&mut self) {
        if self.live.is_empty() {
            self.queued.clear();
            self.palettes.clear();
            self.weights.clear();
            return;
        }
        // Reuse the record scratch, idle between frames.
        self.held_rows.clear();
        self.held_weights.clear();
        self.instances.retain_once(&mut self.queued, |_, state| {
            if let Some(Pending::Pose { palette, weights, .. }) = &mut state.pending {
                let rows = &self.palettes[*palette as usize..][..state.palette_len as usize];
                let words = &self.weights[*weights as usize..][..state.morph_targets as usize];
                *palette = self.held_rows.len() as u32;
                *weights = self.held_weights.len() as u32;
                self.held_rows.extend_from_slice(rows);
                self.held_weights.extend_from_slice(words);
            }
            state.pending.is_some()
        });
        std::mem::swap(&mut self.palettes, &mut self.held_rows);
        std::mem::swap(&mut self.weights, &mut self.held_weights);
        self.held_rows.clear();
        self.held_weights.clear();
    }

    /// Keeps `skinned`'s pose for the next record. Returns `false` if it is ignored.
    fn pose(
        &mut self,
        packet: &FramePacket,
        skinned: &crate::SkinnedInstance,
        slots: &mut InstanceSlots,
        meshes: &[MeshRecord],
    ) -> bool {
        let Some(slot) = slots.slot(skinned.id) else { return false };
        let Some(Skin { state: Some(state), joint_hashes, .. }) = self.instances.slot_mut(slot) else {
            return false;
        };
        let record = &meshes[state.mesh.index()];
        let source = record.deform().expect("deformed instances have deformable meshes");
        let (Some(palette), Some(weights)) = (packet.palette(skinned), packet.morph_weights(skinned)) else {
            return false;
        };
        let targets = source.morph_targets() as usize;
        let weights = &weights[..weights.len().min(targets)];
        if palette.len() != source.palette_len() as usize
            || !palette.iter().all(Affine3A::is_finite)
            || !weights.iter().all(|weight| weight.is_finite())
        {
            return false;
        }
        let mut bounds = posed_bounds(record.bounds, &record.palette_reach, palette);
        let radius = crate::bounds::morph_radius(&record.morph_reach, weights, palette);
        if radius > 0.0 {
            let mut expanded = bounds.unwrap_or(record.bounds);
            expanded.radius += radius;
            bounds = Some(expanded);
        }
        if !radius.is_finite()
            || bounds.is_some_and(|bound| !bound.center.is_finite() || !bound.radius.is_finite())
        {
            return false;
        }
        let conservative = pending_pose_bounds(record.bounds, state.drawn_bounds, bounds);
        if conservative.is_some_and(|bound| !bound.center.is_finite() || !bound.radius.is_finite()) {
            return false;
        }
        state.pending_bounds = bounds;
        slots.set_posed(slot, conservative);
        let morphs = weights.iter().any(|&weight| weight != 0.0);
        // A pose already pending since the last record is overwritten in place: the mesh, and so
        // the sizes, are the same.
        let (palette_at, weights_at) = match state.pending {
            Some(Pending::Pose { palette, weights, .. }) => (palette as usize, weights as usize),
            _ => {
                let at = (self.palettes.len(), self.weights.len());
                self.palettes.resize(at.0 + palette.len(), [[0.0; 4]; 3]);
                self.weights.resize(at.1 + targets, 0.0);
                if state.pending.is_none() {
                    self.queued.push(slot);
                }
                at
            }
        };
        let rows = &mut self.palettes[palette_at..][..palette.len()];
        for (rows, matrix) in rows.iter_mut().zip(palette) {
            *rows = palette_rows(matrix);
        }
        // Its joints' fingerprints, in the copy the last pose taken isn't in (M6 B8).
        let hashes = &mut joint_hashes[state.joints_taken ^ 1];
        for (hash, rows) in hashes.iter_mut().zip(rows.iter()) {
            *hash = fingerprint(std::slice::from_ref(rows));
        }
        let dense = &mut self.weights[weights_at..][..targets];
        dense[..weights.len()].copy_from_slice(weights);
        dense[weights.len()..].fill(0.0);
        state.weight_hashes[state.joints_taken ^ 1] = fingerprint(dense);
        state.pending =
            Some(Pending::Pose { palette: palette_at as u32, weights: weights_at as u32, morphs });
        true
    }

    /// Takes the pending skins of the instances `drawn` says some view draws into this frame's
    /// jobs, each over the prefix of the finest level `drawn` says a view draws it at (M5 D5), and
    /// settles which half each instance draws from; the others keep their poses for the frame
    /// they're drawn again (M5 D3, the module docs). An instance whose prefix grows skins its kept
    /// pose again over it. Call once per recorded frame, before [`Self::frame`] and
    /// [`Self::outputs`].
    pub(crate) fn begin_record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        meshes: &MeshPool,
        drawn: impl Fn(u32) -> Option<u8>,
    ) {
        profiling::scope!("Skinning::begin_record");
        self.recorded = true;
        self.jobs.clear();
        self.taken.clear();
        self.held_rows.clear();
        self.held_weights.clear();
        self.workgroups = 0;
        for &slot in &self.live {
            if let Some(state) = self.instances.state_mut(slot) {
                state.moved = false;
                state.deferred_return = false;
            }
        }
        let records = meshes.records();
        self.keep_undrawn(records, &drawn);
        // The vertices each instance drawn this frame skins (M5 D5).
        let needs = |state: &Deformed, slot: u32| {
            drawn(slot).map(|level| prefix(&records[state.mesh.index()], level))
        };
        // The kept poses skinned again take their room first: a job each, with their palettes and
        // weights. Those of instances drawn again (M5 D3), and of those whose prefix grows (M5 D5).
        let mut returning = (0, 0, 0);
        let mut deferred = 0;
        for &slot in &self.live {
            let Some(Skin { state: Some(state), held, .. }) = self.instances.slot_mut(slot) else { continue };
            let Some(vertex_count) = needs(state, slot) else { continue };
            if held.active || (held.drawn && state.drawn && vertex_count > state.prefix) {
                let jobs = returning.0 + 1;
                let rows = returning.1 + held.rows[held.current].len();
                let words = returning.2 + held.weights[held.current].len();
                if self.frame.fits(frame_bytes(jobs, rows, words)) {
                    returning = (jobs, rows, words);
                } else {
                    state.deferred_return = true;
                    deferred += 1;
                }
            }
        }
        self.admit(records, returning, deferred);
        let (mut skinned, mut vertices, mut joints) = (0, 0, 0);
        let (mut same_pose, mut same_pose_vertices) = (0, 0);
        let (mut still_vertices, mut still_instances) = (0, 0);
        for &slot in &self.queued {
            let Some(Skin { state: Some(state), held, joint_hashes, .. }) = self.instances.slot_mut(slot)
            else {
                continue;
            };
            let Some(pending) = state.pending.take() else { continue };
            let Some(source) = state.source(records) else { continue };
            let record = &records[state.mesh.index()];
            // `keep_undrawn` took the pending skins of those no view draws.
            let vertex_count = drawn(slot).map_or(prefix(record, 0), |level| prefix(record, level));
            let kept = std::mem::replace(&mut held.active, false);
            // Its prefix grows past the last pose skinned: that pose's kept copy fills it in.
            let grown = !kept && held.drawn && state.drawn && vertex_count > state.prefix;
            let mut taken = Taken {
                slot,
                pending: Some(pending),
                drawn: state.drawn,
                bounds: state.pending_bounds,
                kept: false,
                held: kept,
                prefix: state.prefix,
                copied: false,
                held_drawn: held.drawn,
                taken_pose: state.taken_pose,
                joints_taken: state.joints_taken,
            };
            // Drawn again with a new pose, or over a longer prefix: the kept one, positions
            // alone, into the half its previous positions are read from.
            if kept || grown {
                let previous = state.outputs();
                let job = held_job(
                    held,
                    source,
                    vertex_count,
                    self.workgroups,
                    previous,
                    (&mut self.held_rows, &mut self.held_weights),
                    self.uploaded,
                );
                self.jobs.push(job);
                self.workgroups += vertex_count.div_ceil(WORKGROUP_SIZE);
                vertices += vertex_count;
            }
            // Write the half the last drawn pose isn't in.
            state.current ^= 1;
            state.moved = state.drawn;
            state.drawn = true;
            state.prefix = vertex_count;
            let outputs = state.outputs();
            self.jobs.push(job(source, pending, vertex_count, self.workgroups, outputs));
            self.workgroups += vertex_count.div_ceil(WORKGROUP_SIZE);
            skinned += 1;
            vertices += vertex_count;
            if let Pending::Pose { .. } = pending {
                joints += source.palette_len();
                // What it kept of its last pose (M6 B8), over what its outputs held of it: a prefix
                // that grew (M5 D5) skins vertices that pose never had, so they count as moved.
                let counted = vertex_count.min(taken.prefix);
                let counted_level = record.lod_vertices.iter().position(|&vertices| vertices == counted);
                if state.taken_pose
                    && let Some(level) = counted_level
                {
                    let [first, second] = joint_hashes;
                    let (taken, posed) =
                        if state.joints_taken == 0 { (first, second) } else { (second, first) };
                    let weights_held = state.weight_hashes[0] == state.weight_hashes[1];
                    let still = record.joint_sets.stillness(level as u8, taken, posed, weights_held);
                    if still.same {
                        same_pose += 1;
                        same_pose_vertices += counted;
                    }
                    still_vertices += still.vertices;
                    still_instances += u32::from(still.vertices > 0);
                }
            }
            take_pose(state, pending);
            // Short of the whole mesh: a copy, for the frame its prefix grows (M5 D5).
            held.drawn = vertex_count < prefix(record, 0);
            if held.drawn {
                held.keep(pending, source, &self.palettes, &self.weights);
                taken.copied = true;
            }
            self.taken.push(taken);
        }
        // Drawn again without a new pose, or over a longer prefix than its outputs hold: the kept
        // one alone, drawn still, as it would have been.
        for &slot in &self.live {
            let Some(Skin { state: Some(state), held, .. }) = self.instances.slot_mut(slot) else { continue };
            let Some(level) = drawn(slot) else { continue };
            let record = &records[state.mesh.index()];
            let vertex_count = prefix(record, level);
            let grown = held.drawn && state.drawn && vertex_count > state.prefix;
            if state.deferred_return || (!held.active && !grown) {
                continue;
            }
            let Some(source) = state.source(records) else { continue };
            let bounds = state.drawn_bounds;
            self.taken.push(Taken {
                slot,
                pending: None,
                drawn: state.drawn,
                bounds,
                kept: false,
                held: held.active,
                prefix: state.prefix,
                copied: false,
                held_drawn: held.drawn,
                taken_pose: state.taken_pose,
                joints_taken: state.joints_taken,
            });
            held.active = false;
            // The copy is what its outputs hold now, if short of the whole mesh.
            held.drawn = vertex_count < prefix(record, 0);
            state.prefix = vertex_count;
            state.current ^= 1;
            state.moved = false;
            state.drawn = true;
            let mut job = held_job(
                held,
                source,
                vertex_count,
                self.workgroups,
                state.outputs(),
                (&mut self.held_rows, &mut self.held_weights),
                self.uploaded,
            );
            job.flags &= !flags::POSITIONS_ONLY;
            self.jobs.push(job);
            self.workgroups += vertex_count.div_ceil(WORKGROUP_SIZE);
            skinned += 1;
            vertices += vertex_count;
            if !held.rest[held.current] {
                joints += source.palette_len();
            }
        }
        self.stats.skinned = skinned;
        self.stats.vertices = vertices;
        self.stats.joints = joints;
        self.stats.palette_bytes = joints * size_of::<PaletteRows>() as u32;
        self.stats.coarser =
            self.live.iter().filter(|&&slot| drawn(slot).is_some_and(|level| level > 0)).count() as u32;
        self.stats.same_pose = same_pose;
        self.stats.same_pose_vertices = same_pose_vertices;
        self.stats.still_vertices = still_vertices;
        self.stats.still_instances = still_instances;
        // The poses left waiting go first in the next record.
        self.queued.clear();
        std::mem::swap(&mut self.queued, &mut self.waiting);
        if self.jobs.is_empty() {
            return;
        }
        // The palettes follow the header and jobs, the kept poses' after the frame's, and the
        // weights the palettes, so the jobs' offsets become absolute in the frame buffer.
        let palette_row = 1 + JOB_ROWS * self.jobs.len() as u32;
        let palettes = self.uploaded.0 + self.held_rows.len();
        let weight_word = 4 * (palette_row + 3 * palettes as u32);
        for job in &mut self.jobs {
            job.palette += palette_row;
            job.weights += weight_word;
        }
        let bytes = frame_bytes(self.jobs.len(), palettes, self.uploaded.1 + self.held_weights.len());
        debug_assert!(self.frame.fits(bytes), "admitted within the limit");
        // Rewritten whole every frame, so nothing needs keeping.
        self.stale |= self.frame.reserve(device, queue, bytes, 0);
        if std::mem::take(&mut self.stale) || self.bind_group.is_none() {
            let pass = self.pass.as_ref().expect("enabled with the first deformable mesh");
            self.bind_group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("skinning"),
                layout: &pass.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: meshes.deformable_buffer().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry { binding: 1, resource: self.frame.buffer().as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: self.outputs.buffer().as_entire_binding() },
                ],
            }));
        }
    }

    /// The frame [`Self::begin_record`] took its skins for never ran, so what it took is back as
    /// it was: the half each instance draws from, the skins, first in line before the poses the
    /// frame left waiting, and the kept poses (M5 D3).
    pub(crate) fn frame_lost(&mut self) {
        self.recorded = false;
        let Self { taken, instances, queued, palettes, weights, repacked, .. } = self;
        for taken in taken.iter_mut() {
            let Some(Skin { state: Some(state), held, .. }) = instances.slot_mut(taken.slot) else {
                unreachable!("only `prepare` removes instances")
            };
            if taken.kept {
                // Compaction omitted this pose once it went offscreen. Restore the
                // omitted data and offsets before winding back the held copy.
                if *repacked && let Some(Pending::Pose { palette, weights: first, .. }) = &mut taken.pending {
                    *palette = palettes.len() as u32;
                    *first = weights.len() as u32;
                    palettes.extend_from_slice(&held.rows[held.current]);
                    weights.extend_from_slice(&held.weights[held.current]);
                }
                // The pose went into the other copy, with no job: the older copy is the latest again.
                held.current ^= 1;
            } else {
                state.current ^= 1;
            }
            if taken.copied {
                held.current ^= 1;
            }
            held.active = taken.held;
            held.drawn = taken.held_drawn;
            (state.taken_pose, state.joints_taken) = (taken.taken_pose, taken.joints_taken);
            state.prefix = taken.prefix;
            state.drawn = taken.drawn;
            if taken.pending.is_some() {
                state.pending = taken.pending;
            }
        }
        queued.splice(0..0, taken.drain(..).filter(|taken| taken.pending.is_some()).map(|taken| taken.slot));
    }

    /// Takes the pending poses of the instances `drawn` says no view draws this frame into their
    /// kept copies, with no job (M5 D3; the module docs): their outputs keep the last pose drawn,
    /// and the pose waits for the frame they're drawn again. Their bounds move on as a skin's do.
    fn keep_undrawn(&mut self, records: &[MeshRecord], drawn: &impl Fn(u32) -> Option<u8>) {
        let Self { queued, instances, palettes, weights, taken, .. } = self;
        for &slot in queued.iter() {
            let Some(Skin { state: Some(state), held, .. }) = instances.slot_mut(slot) else { continue };
            if state.pending.is_none() || drawn(slot).is_some() {
                continue;
            }
            let Some(pending) = state.pending else { continue };
            let Some(source) = state.source(records) else { continue };
            taken.push(Taken {
                slot,
                pending: Some(pending),
                drawn: state.drawn,
                bounds: state.pending_bounds,
                kept: true,
                held: held.active,
                prefix: state.prefix,
                copied: false,
                held_drawn: held.drawn,
                taken_pose: state.taken_pose,
                joints_taken: state.joints_taken,
            });
            held.keep(pending, source, palettes, weights);
            // Its last pose now, though no job skins it: the one its next is compared with (M6 B8).
            take_pose(state, pending);
            // The latest copy is no longer what its outputs hold: its return skins it whole.
            held.drawn = false;
            held.active = true;
            state.pending = None;
            // As if skinned: a later skin is a move from this pose.
            state.drawn = true;
        }
    }

    /// Decides which pending skins the recorded frame takes (review RA-004), leaving them in
    /// `queued` and the rest in `waiting`. The frame's header, jobs, palettes and weights are one
    /// storage buffer: when they fit its limit, as they always do in practice, every pending skin
    /// is taken with every palette and weight since the last record, as before. Otherwise skins
    /// are taken in the order they were queued while they fit, and the others keep their poses
    /// for the next record: the palettes and weights are put in order, the frame's first (the
    /// `uploaded` ones), then the waiting poses'. `returning` is the room the kept poses drawn
    /// again take (M5 D3), excluding those whose return itself is deferred.
    fn admit(&mut self, records: &[MeshRecord], returning: (usize, usize, usize), deferred: u32) {
        let Self { queued, waiting, instances, palettes, weights, frame, .. } = self;
        waiting.clear();
        let pending = |slot: &u32| instances.get(*slot).is_some_and(|skin| skin.pending.is_some());
        // Repeated slots count twice here, which only errs toward taking the path below.
        let jobs = queued.iter().filter(|slot| pending(slot)).count();
        let (held_jobs, held_rows, held_words) = returning;
        self.repacked = deferred > 0
            || !frame.fits(frame_bytes(
                jobs + held_jobs,
                palettes.len() + held_rows,
                weights.len() + held_words,
            ));
        if !self.repacked {
            self.uploaded = (palettes.len(), weights.len());
            self.deferred = 0;
            return;
        }
        // Each slot once, in the order queued.
        let (mut taken_palettes, mut taken_weights) = (Vec::new(), Vec::new());
        let (mut waiting_palettes, mut waiting_weights) = (Vec::new(), Vec::new());
        let (mut jobs, mut rows, mut words) = returning;
        instances.retain_once(queued, |slot, state| {
            let Some(pending) = state.pending else { return false };
            let Some(source) = state.source(records) else {
                state.pending = None;
                return false;
            };
            let (len, targets) = match pending {
                Pending::Pose { .. } => (source.palette_len() as usize, source.morph_targets() as usize),
                Pending::Rest => (0, 0),
            };
            let taken =
                !state.deferred_return && frame.fits(frame_bytes(jobs + 1, rows + len, words + targets));
            let (into_palettes, into_weights) = if taken {
                (jobs, rows, words) = (jobs + 1, rows + len, words + targets);
                (&mut taken_palettes, &mut taken_weights)
            } else {
                waiting.push(slot);
                (&mut waiting_palettes, &mut waiting_weights)
            };
            if let Pending::Pose { palette, weights: first, morphs } = pending {
                let at = (into_palettes.len() as u32, into_weights.len() as u32);
                into_palettes.extend_from_slice(&palettes[palette as usize..][..len]);
                into_weights.extend_from_slice(&weights[first as usize..][..targets]);
                state.pending = Some(Pending::Pose { palette: at.0, weights: at.1, morphs });
            }
            taken
        });
        // The waiting poses' palettes and weights follow the frame's.
        let uploaded = (taken_palettes.len(), taken_weights.len());
        for &slot in waiting.iter() {
            if let Some(state) = instances.state_mut(slot)
                && let Some(Pending::Pose { palette, weights: first, .. }) = &mut state.pending
            {
                *palette += uploaded.0 as u32;
                *first += uploaded.1 as u32;
            }
        }
        taken_palettes.append(&mut waiting_palettes);
        taken_weights.append(&mut waiting_weights);
        (*palettes, *weights) = (taken_palettes, taken_weights);
        self.uploaded = uploaded;
        self.deferred = deferred + waiting.len() as u32;
        if self.deferred > 0 && !std::mem::replace(&mut self.warned, true) {
            tracing::warn!(
                target: crate::LOG_TARGET,
                poses = self.deferred,
                limit = self.frame.max_size(),
                "a frame's skinning data is full: poses past its limit wait for the next frame"
            );
        }
    }

    /// This recorded frame's skinning work, if it has any.
    pub(crate) fn frame(&self) -> Option<SkinningFrame<'_>> {
        if self.jobs.is_empty() {
            return None;
        }
        let pass = self.pass.as_ref().expect("enabled with the first deformable mesh");
        Some(SkinningFrame {
            pipeline: &pass.pipeline,
            bind_group: self.bind_group.as_ref().expect("built by begin_record"),
            buffer: self.frame.buffer(),
            header: [self.jobs.len() as u32, self.workgroups, 0, 0],
            jobs: &self.jobs,
            palettes: [&self.palettes[..self.uploaded.0], &self.held_rows],
            weights: [&self.weights[..self.uploaded.1], &self.held_weights],
            workgroups: self.workgroups,
        })
    }

    /// Where each deformed instance's streams are this frame.
    pub(crate) fn outputs(&self) -> SkinnedOutputs<'_> {
        SkinnedOutputs { buffer: self.outputs.buffer(), instances: &self.instances }
    }

    pub(crate) fn stats(&self) -> SkinningStats {
        self.stats
    }

    /// Times either buffer grew.
    pub(crate) fn growths(&self) -> buffer::GrowthStats {
        self.outputs.growths() + self.frame.growths()
    }

    /// A new frame buffer that holds at most `bytes` of jobs, palettes and weights, for tests of
    /// a full one.
    #[cfg(test)]
    pub(crate) fn limit_frame(&mut self, device: &wgpu::Device, bytes: u64) {
        self.frame = self.frame.limited(device, 0, bytes);
        self.stale = true;
    }

    /// A new output buffer that holds at most `bytes`, for tests of a full one. Before anything is skinned.
    #[cfg(test)]
    pub(crate) fn limit_outputs(&mut self, device: &wgpu::Device, bytes: u64) {
        self.outputs = self.outputs.limited(device, 0, bytes);
        self.stale = true;
    }
}

/// Admission happens after shadow/light/outline planning, so the published bounds must hold
/// either the old geometry or the pending geometry until the recorded frame is known to run.
fn pending_pose_bounds(
    cooked: crate::bounds::Sphere,
    drawn: Option<crate::bounds::Sphere>,
    pending: Option<crate::bounds::Sphere>,
) -> Option<crate::bounds::Sphere> {
    match (drawn, pending) {
        (None, None) => None,
        (drawn, pending) => Some(drawn.unwrap_or(cooked).union(pending.unwrap_or(cooked))),
    }
}

/// A recorded frame's skinning work: its uploads and its dispatch.
#[derive(Clone, Copy)]
pub(crate) struct SkinningFrame<'a> {
    pipeline: &'a wgpu::ComputePipeline,
    bind_group: &'a wgpu::BindGroup,
    buffer: &'a wgpu::Buffer,
    header: [u32; 4],
    jobs: &'a [Job],
    /// The frame's poses' palettes, then the kept poses' (M5 D3).
    palettes: [&'a [PaletteRows]; 2],
    weights: [&'a [f32]; 2],
    workgroups: u32,
}

impl SkinningFrame<'_> {
    /// Writes the header, jobs, palettes and weights through `belt`, in the frame's uploads.
    pub(crate) fn upload(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        let header = bytemuck::bytes_of(&self.header);
        buffer::stage(belt, encoder, self.buffer, 0, header);
        buffer::stage(belt, encoder, self.buffer, header.len() as u64, bytemuck::cast_slice(self.jobs));
        let mut at = (1 + u64::from(JOB_ROWS) * self.jobs.len() as u64) * 16;
        for part in self.palettes.into_iter().filter(|part| !part.is_empty()) {
            buffer::stage(belt, encoder, self.buffer, at, bytemuck::cast_slice(part));
            at += size_of_val(part) as u64;
        }
        for part in self.weights.into_iter().filter(|part| !part.is_empty()) {
            buffer::stage(belt, encoder, self.buffer, at, bytemuck::cast_slice(part));
            at += size_of_val(part) as u64;
        }
    }

    /// Skins every job's instance. `timestamp_writes` times the pass for the frame graph's GPU
    /// timing.
    pub(crate) fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        labels: bool,
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: labels.then_some("skinning"),
            timestamp_writes,
        });
        pass.set_pipeline(self.pipeline);
        pass.set_bind_group(0, self.bind_group, &[]);
        let (x, y) = dispatch_size(self.workgroups);
        pass.dispatch_workgroups(x, y, 1);
    }
}

/// A grid of `workgroups` workgroups within the 65 535 per dimension every device allows, as
/// the shader linearizes it (row by row). The last row may run past; those workgroups return.
fn dispatch_size(workgroups: u32) -> (u32, u32) {
    const MAX_X: u32 = 65_535;
    let x = workgroups.clamp(1, MAX_X);
    (x, workgroups.div_ceil(x))
}

/// Where each deformed instance's streams are this frame, for its draws.
#[derive(Clone, Copy)]
pub(crate) struct SkinnedOutputs<'a> {
    buffer: &'a wgpu::Buffer,
    instances: &'a Skins,
}

impl SkinnedOutputs<'_> {
    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        self.buffer
    }

    /// The instance in `slot`'s streams, if it is deformed and has been skinned: one whose first
    /// skin waits for room in a frame's data (review RA-004) has nothing to draw yet.
    pub(crate) fn get(&self, slot: u32) -> Option<InstanceOutputs> {
        let state = self.instances.get(slot)?;
        (state.drawn && !state.deferred_return).then(|| state.outputs())
    }
}

/// The bytes of a frame's skinning data with `jobs` jobs, `palettes` palette matrices and
/// `weights` morph weights: the 16-byte header, the jobs, the palettes and the weights, rounded
/// up to 16 bytes.
fn frame_bytes(jobs: usize, palettes: usize, weights: usize) -> u64 {
    let rows = 1 + u64::from(JOB_ROWS) * jobs as u64;
    let palettes = palettes as u64 * size_of::<PaletteRows>() as u64;
    (rows * 16 + palettes + weights as u64 * 4).next_multiple_of(16)
}

/// The job that skins an instance of `source` into `outputs`, starting at workgroup
/// `first_workgroup`, with palette and weights still relative to their arrays.
fn job(
    source: &DeformSource,
    pending: Pending,
    vertex_count: u32,
    first_workgroup: u32,
    outputs: InstanceOutputs,
) -> Job {
    let mut flags = match source.format {
        PositionFormat::Unorm16 => 0,
        PositionFormat::Float32 => flags::FLOAT_POSITIONS,
    };
    let (mut palette, mut weights) = (0, 0);
    if let Pending::Pose { palette: first_matrix, weights: first_weight, morphs } = pending {
        if let Some(skin) = source.skin {
            flags |= flags::SKIN;
            if skin.wide {
                flags |= flags::WIDE_INFLUENCES;
            }
        }
        if morphs {
            flags |= flags::MORPHS;
        }
        (palette, weights) = (3 * first_matrix, first_weight);
    }
    let word = |bytes: u64| u32::try_from(bytes / 4).expect("outputs fit a storage binding");
    let [x, y, z] = source.position_offset;
    let [sx, sy, sz] = source.position_scale;
    Job {
        first_workgroup,
        vertex_count,
        flags,
        palette,
        positions: source.positions,
        shading: source.shading,
        influences: source.skin.map_or(0, |skin| skin.influences),
        morph_offsets: source.morphs.map_or(0, |morphs| morphs.offsets),
        morph_deltas: source.morphs.map_or(0, |morphs| morphs.deltas),
        weights,
        out_positions: word(outputs.positions),
        out_shading: word(outputs.shading),
        position_offset: [x, y, z, 0.0],
        position_scale: [sx, sy, sz, 0.0],
    }
}

/// The job that skins `held`'s latest pose into `outputs`' positions alone
/// ([`flags::POSITIONS_ONLY`]), starting at workgroup `first_workgroup`, its palette and weights
/// appended to `rows` and `weights` (uploaded after the frame's own, which their offsets count
/// from).
fn held_job(
    held: &Held,
    source: &DeformSource,
    vertex_count: u32,
    first_workgroup: u32,
    outputs: InstanceOutputs,
    (rows, weights): (&mut Vec<PaletteRows>, &mut Vec<f32>),
    (first_row, first_weight): (usize, usize),
) -> Job {
    let copy = held.current;
    let pending = if held.rest[copy] {
        Pending::Rest
    } else {
        // The kept poses' palettes and weights follow the frame's own `first_row` and
        // `first_weight`.
        let at = ((first_row + rows.len()) as u32, (first_weight + weights.len()) as u32);
        rows.extend_from_slice(&held.rows[copy]);
        weights.extend_from_slice(&held.weights[copy]);
        Pending::Pose { palette: at.0, weights: at.1, morphs: held.morphs[copy] }
    };
    let mut job = job(source, pending, vertex_count, first_workgroup, outputs);
    job.flags |= flags::POSITIONS_ONLY;
    job
}

/// A palette matrix's fingerprint, or a pose's dense morph weights' (M6 B8): their bits folded a word at
/// a time by a multiply, which a pose computes as it writes them. Told from the last pose's for a count,
/// never for what's drawn, so a collision costs a miscount and nothing else.
fn fingerprint<T: Pod>(values: &[T]) -> u64 {
    let words: &[u32] = bytemuck::cast_slice(values);
    words.iter().fold(0x2545_F491_4F6C_DD1D ^ words.len() as u64, |hash, &word| {
        (hash.rotate_left(5) ^ u64::from(word)).wrapping_mul(0x51_7C_C1_B7_27_22_0A_95)
    })
}

/// A record took `pending` from `state` (M6 B8): a pose's joint hashes become the ones the next pose is
/// compared with, and the bind pose leaves none to compare with.
fn take_pose(state: &mut Deformed, pending: Pending) {
    let posed = matches!(pending, Pending::Pose { .. });
    if posed {
        state.joints_taken ^= 1;
    }
    state.taken_pose = posed;
}

/// `matrix` as the shader reads it: its three rows.
fn palette_rows(matrix: &Affine3A) -> PaletteRows {
    let (axes, t) = (matrix.matrix3, matrix.translation);
    std::array::from_fn(|row| [axes.x_axis[row], axes.y_axis[row], axes.z_axis[row], t[row]])
}

impl SkinningPipeline {
    fn new(device: &wgpu::Device, builds: &PipelineBuilds, sources: &ShaderSources) -> Self {
        let storage = |binding, read_only, min_size: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(min_size),
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skinning"),
            entries: &[storage(0, true, 4), storage(1, true, 16), storage(2, false, 4)],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skinning"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = Self::pipeline(device, &pipeline_layout, builds, sources);
        Self { layout, pipeline_layout, pipeline }
    }

    /// The pass's pipeline on `layout`, from the skinning program in `sources`.
    fn pipeline(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> wgpu::ComputePipeline {
        builds.compute(
            device,
            PipelineFamily::Skinning,
            &wgpu::ComputePipelineDescriptor {
                label: Some("skinning"),
                layout: Some(layout),
                module: &shaders::module(device, Program::Skinning, sources),
                entry_point: Some("cs_skinning"),
                compilation_options: Default::default(),
                cache: builds.cache(),
            },
        )
    }
}

/// The CPU reference: what `shaders/skinning.wgsl` computes, step for step, for the tests.
#[cfg(test)]
pub(crate) mod reference {
    use glam::{Affine3A, Quat, Vec3};
    use sapphire_assets::mesh::{Mesh, Vertex, VertexShading, oct_decode, oct_encode};

    /// `mesh`'s vertices morphed by `weights` (dense, per target) and skinned by `palette` (empty
    /// for a mesh without a skin), as the skinning pass writes them: positions, and both normals
    /// after their snorm16 round trip, the outline normal through the tangent frame of the normal
    /// as written.
    pub(crate) fn deform(mesh: &Mesh, palette: &[Affine3A], weights: &[f32]) -> Vec<Vertex> {
        let mut vertices: Vec<Vertex> =
            (0..mesh.streams.len()).map(|v| mesh.streams.vertex(v).expect("in range")).collect();
        let mut normals: Vec<Vec3> = vertices.iter().map(|v| Vec3::from(v.normal)).collect();
        // Any non-zero weight morphs the whole instance, which re-encodes every normal.
        let morphs = weights.iter().any(|&w| w != 0.0);
        if morphs {
            for (target, morph) in mesh.morph_targets.iter().enumerate() {
                let first = morph.first_delta as usize;
                let weight = weights[target];
                if weight == 0.0 {
                    continue;
                }
                for delta in &mesh.morph_deltas[first..first + morph.delta_count as usize] {
                    let v = delta.vertex() as usize;
                    let p = Vec3::from(vertices[v].position) + weight * Vec3::from(delta.position());
                    vertices[v].position = p.to_array();
                    normals[v] += weight * Vec3::from(delta.normal());
                }
            }
        }
        let skinned = mesh.skin.is_some() && !palette.is_empty();
        for (v, vertex) in vertices.iter_mut().enumerate() {
            let mut normal = Vec3::from(vertex.normal);
            let mut outline = Vec3::from(vertex.outline_normal);
            if morphs {
                // The outline normal turns as the normal does.
                let morphed = normals[v].normalize_or(Vec3::Z);
                outline = Quat::from_rotation_arc(normal, morphed) * outline;
                normal = round_trip(morphed);
            }
            if let Some(skin) = mesh.skin.as_ref().filter(|_| skinned) {
                let influence = skin.influences.get(v).expect("one per vertex");
                let mut blended = Affine3A::ZERO;
                for (bind, weight) in influence.binds.iter().zip(influence.weights) {
                    let weight = f32::from(weight) / 255.0;
                    let m = palette[*bind as usize];
                    blended.matrix3 += m.matrix3 * weight;
                    blended.translation += m.translation * weight;
                }
                vertex.position = blended.transform_point3(Vec3::from(vertex.position)).to_array();
                normal = round_trip(blended.matrix3 * normal);
                outline = blended.matrix3 * outline;
            }
            if morphs || skinned {
                outline =
                    Vec3::from(VertexShading::new(normal.to_array(), outline.to_array()).outline_normal());
            }
            vertex.normal = normal.to_array();
            vertex.outline_normal = outline.to_array();
        }
        vertices
    }

    /// `n` normalized and through the shading stream's octahedral snorm16 encoding.
    fn round_trip(n: Vec3) -> Vec3 {
        Vec3::from(oct_decode(oct_encode(n.normalize_or(Vec3::Z).to_array())))
    }
}

#[cfg(test)]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    #[test]
    fn pending_shrinks_keep_the_last_drawn_geometry_inside_published_bounds() {
        use crate::bounds::Sphere;
        let cooked = Sphere { center: Vec3::ZERO, radius: 1.0 };
        let drawn = Sphere { center: Vec3::new(8.0, 1.0, -2.0), radius: 3.0 };
        let held = pending_pose_bounds(cooked, Some(drawn), None).expect("old geometry still draws");
        for sphere in [cooked, drawn] {
            for direction in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z] {
                let point = sphere.center + direction * sphere.radius;
                assert!(point.distance(held.center) <= held.radius + 1e-5);
            }
        }
        assert_eq!(pending_pose_bounds(cooked, None, None), None, "committed bind pose uses cooked bounds");
    }

    #[test]
    fn jobs_are_five_rows_and_palettes_their_rows() {
        assert_eq!((size_of::<Job>(), JOB_ROWS), (80, 5));
        let matrix =
            Affine3A::from_cols_array(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0]);
        assert_eq!(
            palette_rows(&matrix),
            [[1.0, 4.0, 7.0, 10.0], [2.0, 5.0, 8.0, 11.0], [3.0, 6.0, 9.0, 12.0]]
        );
    }

    /// A fingerprint follows every bit of a matrix or of weights, and their count, so a joint that moves
    /// at all, even by one bit of one row, reads as moved (M6 B8), and taking one allocates nothing.
    #[test]
    fn a_fingerprint_tells_any_move_apart() {
        let rows = palette_rows(&(Affine3A::from_rotation_y(0.7) * Affine3A::from_translation(Vec3::Y)));
        let hash = fingerprint(&[rows]);
        assert_eq!(fingerprint(&[{ rows }]), hash, "the same matrix, the same fingerprint");
        for (row, column) in [(0, 0), (1, 3), (2, 2)] {
            let mut moved = rows;
            moved[row][column] = f32::from_bits(moved[row][column].to_bits() ^ 1);
            assert_ne!(fingerprint(&[moved]), hash, "row {row}, column {column}");
        }
        assert_ne!(fingerprint(&[[[0.0f32; 4]; 3]]), fingerprint(&[[[-0.0f32; 4]; 3]]), "a zero's sign");
        assert_ne!(fingerprint(&[0.5f32, 0.0]), fingerprint(&[0.5f32, 0.0, 0.0]), "a weight more");
        assert_ne!(fingerprint(&[0.5f32, 0.0]), fingerprint(&[0.5f32, 1e-30]), "a weight that moved");
        let (_, allocated) = sapphire_core::alloc::count_in_scope(|| fingerprint(&[rows]));
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocated.allocations, 0, "a fingerprint allocates nothing");
        }
    }

    /// What a pose kept of the last (M6 B8): the vertices of the sets whose every joint held, and whose
    /// weights did too if a morph target moves them, over the level's prefix, the coarsest's past the levels
    /// there are; the whole pose only when every joint and weight held. No joint held, or all, is settled
    /// without the sets; a mix walks them. None of it allocates.
    #[test]
    fn stillness_is_the_sets_whose_joints_and_weights_held() {
        // Sets {0}, {0, 3}, {5} and {5} morphed; two levels.
        let sets = JointSets {
            joints: vec![0, 0, 3, 5, 5],
            ends: vec![1, 3, 4, 5],
            morphed: vec![false, false, false, true],
            vertices: vec![10, 6, 4, 2, 7, 0, 3, 1],
            totals: vec![24, 9],
            morphed_totals: vec![3, 1],
            levels: 2,
        };
        let taken = [1, 2, 3, 4, 5, 6];
        let moved = |which: &[usize]| {
            let mut posed = taken;
            for &joint in which {
                posed[joint] += 100;
            }
            posed
        };
        let still = |level, posed: &[u64], weights| sets.stillness(level, &taken, posed, weights);
        let all = moved(&[]);
        assert_eq!(still(0, &all, true), Stillness { same: true, vertices: 24 }, "the same pose");
        assert_eq!(still(1, &all, true), Stillness { same: true, vertices: 9 });
        assert_eq!(still(0, &all, false), Stillness { same: false, vertices: 21 }, "the face's mouth moved");
        assert_eq!(
            still(9, &all, false),
            Stillness { same: false, vertices: 8 },
            "past the levels: the coarsest's"
        );
        let none = moved(&[0, 1, 2, 3, 4, 5]);
        assert_eq!(still(0, &none, true), Stillness { same: false, vertices: 0 }, "every joint moved");
        assert_eq!(still(0, &moved(&[3]), true).vertices, 20, "the set with 3 moves");
        assert_eq!(still(0, &moved(&[3]), false).vertices, 17, "and the morphed set");
        assert_eq!(still(0, &moved(&[0]), true).vertices, 10, "both sets with 0 move");
        assert_eq!(still(0, &moved(&[5]), true).vertices, 14, "both sets with 5 move");
        assert_eq!(still(0, &moved(&[1]), true).vertices, 24, "a joint no vertex follows");
        assert!(!still(0, &moved(&[1]), true).same, "is still another pose");
        for (posed, weights) in [(&moved(&[3]), false), (&all, false), (&none, true)] {
            let (_, allocated) = sapphire_core::alloc::count_in_scope(|| still(0, posed, weights));
            if sapphire_core::alloc::PER_THREAD_COUNTS {
                assert_eq!(allocated.allocations, 0, "telling what held allocates nothing");
            }
        }
        let unskinned = JointSets::default();
        assert_eq!(unskinned.stillness(0, &[], &[], true), Stillness { same: true, vertices: 0 }, "no sets");
    }

    #[test]
    fn dispatches_cover_every_workgroup_within_the_limit() {
        assert_eq!(dispatch_size(1), (1, 1));
        assert_eq!(dispatch_size(65_535), (65_535, 1));
        assert_eq!(dispatch_size(65_536), (65_535, 2));
        let (x, y) = dispatch_size(300_000);
        assert!(x * y >= 300_000 && x * (y - 1) < 300_000);
    }

    fn unposed() -> Deformed {
        Deformed {
            mesh: MeshHandle::from_raw(0),
            first: 10,
            vertex_count: 100,
            prefix: 100,
            palette_len: 0,
            morph_targets: 0,
            current: 0,
            drawn: false,
            moved: false,
            deferred_return: false,
            pending: None,
            taken_pose: false,
            joints_taken: 0,
            weight_hashes: [0; 2],
            drawn_bounds: None,
            pending_bounds: None,
        }
    }

    #[test]
    fn sparse_skins_reuse_their_own_pose_storage_and_keep_queue_order() {
        let mut skins = Skins::default();
        let high = PAGE as u32 * 1500;
        let (large, small) = (high + PAGE as u32 - 1, high);
        let state = |palette_len| Deformed { palette_len, ..unposed() };
        skins.insert(large, state(512));
        skins.insert(small, state(2));
        skins.insert(large + 1, state(4));
        assert_eq!(skins.pages.iter().flatten().count(), 2, "only the pages with skins");
        let skin = skins.slot_mut(large).expect("placed");
        skin.held.active = true;
        skin.held.drawn = true;
        skin.held.weights[0].resize(512, 1.0);
        skin.joint_hashes[0][0] = 5;
        let mut queue = vec![small, 10, small, large, high + 1, large, large + 1];
        let (_, allocated) = sapphire_core::alloc::count_in_scope(|| {
            // Reuse in removal order, so a stack of spare rows would exchange the allocations.
            assert!(skins.remove(large).is_some());
            assert!(skins.remove(small).is_some());
            assert!(skins.remove(large).is_none());
            assert!(skins.get(large).is_none());
            skins.insert(large, state(512));
            skins.insert(small, state(2));
            skins.retain_once(&mut queue, |slot, _| slot != large + 1);
            skins.retain_once(&mut queue, |_, _| true);
        });
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocated.allocations, 0, "each slot reused its own buffers");
        }
        assert_eq!(queue, [small, large]);
        let skin = skins.slot_mut(large).expect("reused");
        assert!(!skin.held.active && !skin.held.drawn);
        assert_eq!(skin.joint_hashes[0][0], 0);
        assert!(skin.held.weights[0].capacity() >= 512);
        assert_eq!(skins.slot_mut(small).expect("reused").held.weights[0].capacity(), 0);
    }

    #[test]
    fn instances_alternate_halves_and_draw_still_when_not_skinned() {
        let mut state = unposed();
        let base = 10 * OUTPUT_VERTEX_BYTES;
        let skin = |state: &mut Deformed| {
            state.current ^= 1;
            state.moved = state.drawn;
            state.drawn = true;
        };
        skin(&mut state);
        let first = state.outputs();
        assert_eq!(
            first,
            InstanceOutputs { positions: base + 1200, previous: base + 1200, shading: base + 2400 }
        );
        skin(&mut state);
        assert_eq!(
            state.outputs(),
            InstanceOutputs { positions: base, previous: base + 1200, shading: base + 2400 }
        );
        state.moved = false;
        assert_eq!(state.outputs().previous, base, "a frame that doesn't skin it draws it still");
    }

    #[test]
    fn jobs_flag_what_their_pose_needs() {
        let source = DeformSource {
            vertex_count: 100,
            format: PositionFormat::Unorm16,
            positions: 4,
            shading: 204,
            surface: 404,
            skin: Some(crate::mesh_pool::SkinSource { influences: 604, wide: true, palette_len: 3 }),
            morphs: Some(crate::mesh_pool::MorphSource { offsets: 904, deltas: 1005, targets: 2 }),
            ..DeformSource::default()
        };
        let outputs = InstanceOutputs { positions: 64, previous: 64, shading: 2464 };
        let rest = job(&source, Pending::Rest, 60, 7, outputs);
        assert_eq!((rest.flags, rest.first_workgroup, rest.vertex_count), (0, 7, 60), "the bind pose");
        assert_eq!((rest.out_positions, rest.out_shading), (16, 616));
        let posed = job(&source, Pending::Pose { palette: 2, weights: 6, morphs: true }, 60, 7, outputs);
        assert_eq!(posed.flags, flags::SKIN | flags::WIDE_INFLUENCES | flags::MORPHS);
        assert_eq!((posed.palette, posed.weights, posed.influences, posed.morph_deltas), (6, 6, 604, 1005));
        let still_face =
            job(&source, Pending::Pose { palette: 0, weights: 0, morphs: false }, 60, 0, outputs);
        assert_eq!(still_face.flags & flags::MORPHS, 0, "all-zero weights skip the morph loop");
    }
}
