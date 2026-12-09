//! The foliage field (M6 G2a; spec §5.12 "Foliage", m6-plan §3 "Foliage as a field"): a zone's
//! scattered plants drawn as data, not entities. A plant is 16 bytes ([`FieldInstance`], the cooked
//! `sapphire_zone::foliage::ScatterInstance` as it lies), where an entity pays a 192-byte instance, a
//! draw record and a slot in every view's list.
//!
//! # What it holds
//!
//! The kinds a zone's foliage document names ([`FieldKind`]: a static foliage mesh each, and whether
//! it casts shadows), set once a zone ([`Renderer::set_field_kinds`](crate::Renderer::set_field_kinds)),
//! and the cells a zone has active, each a list of chunks ([`FieldChunk`]: one kind's plants whose
//! roots lie in one 16 m square, with the box around their roots), placed and taken out a cell at
//! a time ([`Renderer::place_field_cell`](crate::Renderer::place_field_cell),
//! [`Renderer::remove_field_cell`](crate::Renderer::remove_field_cell): what the stage calls with
//! the cells a zone's `CellHost::place_scatter` holds at their activation (M6 G2b), and the sandbox's
//! `--foliage field` stand and the tests). Every
//! placed plant lies in one storage buffer, written again whole when a cell comes or goes.
//!
//! # A frame
//!
//! - **Culling, on the CPU, by chunk:** each chunk's roots grown by its kind's mesh at the largest
//!   scale a plant may take (2) and by the frame's wind margin (the `foliage` module's
//!   [`WindPush`](crate::foliage)), tested against the main view's padded frustum; the main view's
//!   list serves the scene prepass and the main pass alike. Each cascade the frame draws tests the
//!   same boxes, as spheres, against its fit, and leaves out the kinds that cast no shadow: grass
//!   (G6b's opaque blades) casts none on any tier, which only the field can keep, since no material
//!   holds a shadow flag.
//! - **Levels, by chunk and kind:** a chunk draws its kind's mesh at the level its nearest point's
//!   distance from the camera reaches in [`FieldSettings::level_distances`], clamped to the levels
//!   the mesh has, with hysteresis: it goes coarser as soon as it is past a distance, and comes back
//!   finer only once within [`LEVEL_RETURN`] of it; a camera cut chooses afresh. A cascade draws a
//!   chunk at the main view's level for it (or by its distance, if the main view didn't draw it).
//! - **Canopy proxies in the cascades (M6 G3):** where the tier's [`FieldSettings::proxies`] is on,
//!   a kind whose mesh carries a canopy proxy (`Mesh::proxy`, a tree's foliage bake) casts it,
//!   opaque, in place of its alpha-tested submeshes at every level; its wood casts as itself. A
//!   crown's shadow is then a few soft hulls rather than every card's alpha test.
//! - **One instanced draw a view, kind, level and submesh:** the chunks of a kind at a level make
//!   runs of the plant buffer (neighbouring chunks merged), listed with how many of the draw's
//!   plants come before each; `instance_index` counts from 0 across the draw, and the vertex stage
//!   finds its plant by halving the runs (`foliage.wgsl`'s `field_plant`). No first instance and no
//!   base vertex, so it draws on every backend the renderer does (the iOS Simulator has neither).
//!   Each draw's record is a uniform block at a dynamic offset. Draws past the tier's cap
//!   ([`FieldSettings::max_draws`]) are left out, coarsest first, and counted.
//!
//! # Pipelines
//!
//! Foliage's program through the field's vertex stages, on the field's group 2 (foliage's material
//! blocks and wind, then the draw block, the runs and the plants): the main pass's, the scene
//! prepass's and the casters', each opaque and alpha-tested, for each position format the kinds'
//! meshes use: six where the scene prepass is read and shadows are on, four on Mobile-Low, which
//! reads no prepass. They are built when a zone sets its kinds, the load that opens a zone with
//! scatter, and never for a zone without; shader edits rebuild them on the next frame. Their
//! fragment stages are the entities' own, so a plant shades as an entity of the same mesh at the
//! same transform does, but for local lights on the per-object path (Mobile-High and Mobile-Low),
//! whose lists are by instance slot, which a plant hasn't: there it takes none
//! (`FOLIAGE_FIELD`). A frame that draws the field keeps the main pass's own depth
//! ([`MainDepth::Own`](crate::MainDepth)): the field has no `Equal` twins.
//!
//! # What it can't yet do
//!
//! A level switch pops rather than crossfading by dither: G3's trees have four levels, but a
//! dithered fade would cost the opaque variants their hidden-surface removal, and isn't built. The
//! debug views' replays don't know the field. Its pipelines are the pipeline inventory's
//! `foliage_field` entry (M6 G2b): a warm-up builds them off the frame for the foliage-family
//! position formats the inventory names, which a zone with foliage declares; a tier change builds
//! the formats it held in its own build and swaps them in, keeping the plants; and a kind set whose
//! format nothing built builds it on the frame thread, as a first use. Rocks stay zone props: the
//! field draws foliage-family meshes alone.

use std::collections::BTreeMap;
use std::ops::Range;
use std::time::Duration;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use sapphire_assets::material::MaterialFamily;
use sapphire_assets::mesh::{PositionFormat, VertexFoliage, VertexShading, VertexSurface};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::bounds::Sphere;
use crate::counts::PassCounts;
use crate::draw::MeshDraws;
use crate::frame::CameraData;
use crate::materials::MaterialRecord;
use crate::mesh_pool::{MeshPool, MeshRecord, MeshStreams};
use crate::pipelines::{
    Coverage, FOLIAGE_WIND_BINDING, FieldLayouts, FieldPiece, FrameGroup, Layouts, MeshPass, Pipelines,
    mesh_draw, slot,
};
use crate::shader_builds::Step;
use crate::shadows::MAX_CASCADES;
use crate::shadows::fit::CascadeFit;
use crate::shadows::plan::FieldCasters;
use crate::view_cull::{Frustum, PAD_PIXELS};
use crate::wind::WindBuffer;
use crate::{MaterialHandle, MeshHandle};

/// The smallest scale a plant takes: its scale byte 0 (`sapphire_zone::foliage::MIN_SCALE`).
pub const MIN_SCALE: f32 = 0.5;
/// The largest: its scale byte 255, what culling grows a chunk by.
pub const MAX_SCALE: f32 = 2.0;
/// A chunk comes back a level finer once its distance is within this share of the level's switch.
pub const LEVEL_RETURN: f32 = 0.9;
/// The levels a field draw can choose among.
const LEVELS: usize = crate::counts::MESH_LEVELS;

/// One plant: its root and its packed yaw, scale, tint and flags, byte for byte the cooked
/// `sapphire_zone::foliage::ScatterInstance` (a cooked set's instances cast to these).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FieldInstance {
    /// Its root, in metres in the world.
    pub position: [f32; 3],
    /// Yaw in bits 0 to 7, scale in 8 to 15, tint in 16 to 23, flags in 24 to 31.
    pub packed: u32,
}

const _: () = assert!(size_of::<FieldInstance>() == 16);

impl FieldInstance {
    /// A plant at `position`, packed from its four bytes.
    #[must_use]
    pub fn new(position: Vec3, yaw: u8, scale: u8, tint: u8, flags: u8) -> Self {
        Self { position: position.to_array(), packed: u32::from_le_bytes([yaw, scale, tint, flags]) }
    }

    /// Its yaw about +Y, `byte · 2π / 256` radians.
    #[must_use]
    pub fn yaw(self) -> f32 {
        f32::from(self.packed.to_le_bytes()[0]) * (std::f32::consts::TAU / 256.0)
    }

    /// Its scale, `0.5 · 4^(byte / 255)`, from [`MIN_SCALE`] to [`MAX_SCALE`].
    #[must_use]
    pub fn scale(self) -> f32 {
        MIN_SCALE * (2.0 * f32::from(self.packed.to_le_bytes()[1]) / 255.0).exp2()
    }

    /// Its object-to-world transform, as the vertex stages build it (`field_world_from_object`): its
    /// scale, then its yaw, then its root. The GPU's `cos` and `sin` may differ from these in the
    /// last bits but at a yaw of 0.
    #[must_use]
    pub fn world_from_object(self) -> Mat4 {
        let (sin, cos) = self.yaw().sin_cos();
        let scale = self.scale();
        Mat4::from_cols(
            glam::Vec4::new(cos * scale, 0.0, -sin * scale, 0.0),
            glam::Vec4::new(0.0, scale, 0.0, 0.0),
            glam::Vec4::new(sin * scale, 0.0, cos * scale, 0.0),
            Vec3::from(self.position).extend(1.0),
        )
    }
}

/// A kind of plant the field draws: a static mesh cooked with its foliage stream, drawing with
/// foliage materials (submeshes of other families draw nothing here), whether it casts shadows,
/// and whether it's the grass ring's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldKind {
    pub mesh: MeshHandle,
    /// Off for grass (G6b's blades), which casts no shadow on any tier.
    pub casts_shadows: bool,
    /// Placed about the camera out to [`FieldSettings::grass_ring`] (a zone's grass, M6 W15a): its
    /// plants shrink into the ground over the ring's last [`GRASS_FADE`] metres. Off for every
    /// other kind, grass placed otherwise among them (a stand's), which stands whole at any
    /// distance. Nothing refuses a kind both ring grass and casting: its casters wouldn't shrink
    /// (`vs_foliage_field_caster`), so it would cast whole in the band. The zone never sets both.
    pub ring_grass: bool,
}

/// One chunk of a cell: one kind's plants whose roots lie in one chunk square, and the box around
/// their roots (`sapphire_zone::foliage::ScatterChunk`).
#[derive(Clone, Copy, Debug)]
pub struct FieldChunk<'a> {
    /// Its kind's index in the kinds [`Renderer::set_field_kinds`](crate::Renderer::set_field_kinds) set.
    pub kind: u32,
    pub roots_min: Vec3,
    pub roots_max: Vec3,
    pub instances: &'a [FieldInstance],
}

/// Why the field refuses kinds or a cell.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FieldError {
    #[error("field kind {kind}'s mesh is stale or freed")]
    StaleMesh { kind: usize },
    #[error("field kind {kind}'s mesh isn't a static mesh with a foliage stream and a foliage material")]
    NotFoliage { kind: usize },
    #[error("chunk {chunk} names kind {kind}, past the {kinds} kinds set")]
    NoKind { chunk: usize, kind: u32, kinds: usize },
    #[error("chunk {chunk}'s box isn't finite, or is inside out")]
    BadBox { chunk: usize },
    #[error("the field holds at most {max} plants")]
    TooManyPlants { max: u64 },
}

/// The field's tier settings (`tiers.ron`'s `foliage_field`; see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct FieldSettings {
    /// Whether the field draws at all (the sandbox's `--foliage-field`): off, it builds and draws
    /// nothing, whatever a zone places.
    pub enabled: bool,
    /// The distances, in whole metres from the camera to a chunk's nearest point, past which a chunk
    /// draws level 1, 2 and 3, ascending.
    pub level_distances: [u32; LEVELS - 1],
    /// The most field draws a view (the main view, or a cascade) makes; past it the coarsest are
    /// left out. Exit test 11's foliage draws: 150, 150, 60 and 40.
    pub max_draws: u32,
    /// Whether a kind with a canopy proxy casts it in the cascades in its leaves' place (M6 G3, the
    /// sandbox's `--tree-proxies`); off, its cards cast as they draw.
    pub proxies: bool,
    /// The grass ring's radius, in whole metres (M6 W15a): a zone's grass is placed in the chunks whose square
    /// comes nearer the camera than this, and none past it (0 places none, the sandbox's `--grass off`). 60,
    /// 45, 40 and 25 a tier.
    pub grass_ring: u32,
}

impl Default for FieldSettings {
    /// Desktop-High's: on, levels from 40, 90 and 160 m, 150 draws, proxies cast, grass to 60 m.
    fn default() -> Self {
        Self { enabled: true, level_distances: [40, 90, 160], max_draws: 150, proxies: true, grass_ring: 60 }
    }
}

impl FieldSettings {
    /// Checks the distances ascend from above 0, and the cap is at least 1.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        let distances = self.level_distances;
        let ascending = distances.windows(2).all(|pair| pair[0] < pair[1]);
        if distances[0] == 0 || !ascending {
            return Err(("foliage_field.level_distances", "must be positive and ascending"));
        }
        if self.max_draws == 0 {
            return Err(("foliage_field.max_draws", "must be at least 1"));
        }
        Ok(())
    }

    /// The level a chunk `distance` metres away draws at, of a mesh's `levels`, held at `held` by
    /// hysteresis: coarser at once past a switch, finer only within [`LEVEL_RETURN`] of one.
    #[must_use]
    pub(crate) fn level(&self, distance: f32, levels: usize, held: Option<u8>) -> u8 {
        let last = levels.clamp(1, LEVELS) as u8 - 1;
        let past = |at: f32| self.level_distances.iter().filter(|&&switch| at > switch as f32).count() as u8;
        let fresh = past(distance).min(last);
        let Some(held) = held.map(|held| held.min(last)) else { return fresh };
        if fresh > held {
            return fresh;
        }
        // Finer only where the distance is within the return share of the finer level's switch.
        let finer = past(distance / LEVEL_RETURN).min(last);
        if finer < held { finer } else { held }
    }
}

/// The field's counters from the last prepared frame (rule R9), against the foliage CPU row (0.15 /
/// 0.2 / 0.25 / 0.4 ms) and the foliage draws (150 / 150 / 60 / 40).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldStats {
    /// Kinds set, and cells, chunks and plants placed: what the field holds resident.
    pub kinds: u32,
    pub cells: u32,
    pub chunks: u32,
    pub plants: u32,
    /// The plant buffer's bytes on the GPU (16 a plant), and the runs' and draw blocks'.
    pub resident_bytes: u64,
    /// The main view's chunks tested, culled and drawn.
    pub chunks_tested: u32,
    pub chunks_culled: u32,
    pub chunks_drawn: u32,
    /// The main view's plants drawn by level, LOD0 first.
    pub plants_by_level: [u32; LEVELS],
    /// The main view's draws, and those past the cap left out.
    pub draws: u32,
    pub draws_over_cap: u32,
    /// Over the cascades drawn: chunks that cast, chunks of kinds that cast no shadow left out,
    /// caster draws, and those past the cap left out.
    pub caster_chunks: u32,
    pub casters_left_out: u32,
    pub caster_draws: u32,
    pub caster_draws_over_cap: u32,
    /// Over the cascades drawn (M6 G3): plants cast through their kind's canopy proxy, and plants
    /// cast with their leaf cards (a kind without a proxy, or proxies off).
    pub proxy_casters: u32,
    pub card_casters: u32,
    /// The field's pipelines built.
    pub pipelines: u32,
    /// This frame's lay-outs of every cell's plants (0 or 1: a cell placed or taken out lays out
    /// the whole field), and the plant bytes it wrote to the GPU, the whole buffer's (M6 W15a: the
    /// grass ring's chunks change cells every few frames as the eye moves).
    pub repacks: u32,
    pub plant_bytes_uploaded: u64,
    /// The CPU time culling and listing took this frame.
    pub cull_time: Duration,
}

/// One field draw: a submesh of a kind's mesh at a level, over the plants of its runs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FieldDraw {
    /// Its block's index in the frame's draw blocks.
    pub block: u32,
    pub format: PositionFormat,
    pub coverage: Coverage,
    pub material: MaterialHandle,
    pub first_vertex: u32,
    /// Its mesh's first element in the pool's foliage buffer.
    pub foliage: u32,
    pub indices: Range<u32>,
    pub plants: u32,
    pub level: u8,
}

/// A field draw's record, `foliage.wgsl`'s `FieldDraw`: 64 bytes, at a dynamic offset.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct FieldDrawBlock {
    pub position_offset: [f32; 3],
    pub material: u32,
    pub position_scale: [f32; 3],
    pub first_run: u32,
    pub uv_transform: [f32; 4],
    pub run_count: u32,
    /// The grass ring's radius for a grass kind's draw, in metres: its plants shrink into the
    /// ground over the last `fade` metres inside it, [`GRASS_FADE`] (M6 W15a), the shader's only
    /// copy of it. `ring` 0 for every other draw: no fade.
    pub ring: f32,
    pub fade: f32,
    pub pad: u32,
}

/// The band inside the grass ring's edge over which a grass kind's plants shrink into the ground,
/// in metres (M6 W15a): half a chunk. A chunk let go of holds none drawn whatever the band's width,
/// since the ring keeps a chunk until its square is past the ring by its margin
/// (`sapphire_world::field::ring::MARGIN`), so every root in it is past the edge.
pub const GRASS_FADE: f32 = 8.0;

const _: () = assert!(size_of::<FieldDrawBlock>() == 64);

/// A run of the plant buffer in a draw: its first plant, and how many of the draw's plants come
/// before it.
type Run = [u32; 2];

/// A placed chunk.
#[derive(Clone, Copy, Debug)]
struct Chunk {
    kind: u32,
    roots: (Vec3, Vec3),
    /// Its first plant in its cell's, and in the field's buffer.
    local: u32,
    first: u32,
    count: u32,
    /// The level the main view drew it at last frame, for hysteresis.
    held: Option<u8>,
    /// The level its plants cast at last frame (the main view's, or by distance), where its kind
    /// casts and draws: a change leaves the kept cascades' maps of it stale.
    cast: Option<u8>,
}

/// A placed cell: its chunks and their plants, in its own order.
#[derive(Clone, Debug, Default)]
struct Cell {
    chunks: Vec<Chunk>,
    plants: Vec<FieldInstance>,
}

/// A submesh a kind draws at a level.
#[derive(Clone, Copy, Debug)]
struct KindSubmesh {
    indices: (u32, u32),
    material: MaterialHandle,
    slot: u32,
    coverage: Coverage,
}

/// A kind, resolved this frame from its mesh's record: what its draws bind.
#[derive(Clone, Debug, Default)]
struct KindDraws {
    /// `None` where its mesh is stale or can't draw here: its chunks draw nothing.
    format: Option<PositionFormat>,
    first_vertex: u32,
    foliage: u32,
    dequantize: crate::gpu_types::Dequantize,
    /// How far past its roots a plant reaches: its mesh's bounds at the largest scale, and the
    /// frame's wind margin.
    reach: f32,
    /// Per level, its foliage submeshes.
    levels: Vec<Vec<KindSubmesh>>,
    /// Its canopy proxy (M6 G3), opaque, in its leaves' material.
    proxy: Option<KindSubmesh>,
}

/// A chunk a view draws: its kind, level and plants, and its distance from the eye (an `f32`'s
/// bits, which order as the distances do).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Listed {
    level: u8,
    kind: u32,
    first: u32,
    count: u32,
    near: u32,
}

/// A kind's chunks at a level in a view's list, drawn together: its level, its nearest chunk's
/// distance, and its listed chunks.
type Group = (u8, u32, Range<usize>);

/// What a frame's field needs from the renderer.
pub(crate) struct FieldFrameInputs<'a> {
    pub meshes: &'a MeshPool,
    pub materials: &'a [MaterialRecord],
    /// The main view's camera, and its scene's size in pixels; `None` draws nothing.
    pub camera: Option<(&'a CameraData, (u32, u32))>,
    /// A camera cut: levels are chosen afresh.
    pub cut: bool,
    pub settings: FieldSettings,
    /// How far the frame's wind can carry a plant of a mesh past its bounds.
    pub margin: &'a dyn Fn(&MeshRecord) -> f32,
    /// The cascades this frame draws.
    pub cascades: [Option<CascadeFit>; MAX_CASCADES],
    /// Foliage's material blocks and the wind, which the field's group 2 binds.
    pub foliage_materials: &'a wgpu::Buffer,
    pub wind: &'a wgpu::Buffer,
}

/// The foliage field: its CPU side's lists and its GPU side.
pub(crate) struct FoliageField {
    lists: FieldLists,
    gpu: FieldGpu,
}

impl std::fmt::Debug for FoliageField {
    /// Its counters: the lists and buffers are too many to print.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("FoliageField").field("stats", &self.stats()).finish_non_exhaustive()
    }
}

/// The field's CPU side: its kinds, cells and plants, and a frame's lists.
#[derive(Default)]
struct FieldLists {
    kinds: Vec<FieldKind>,
    cells: BTreeMap<[i32; 2], Cell>,
    /// Every placed plant, cell after cell, as the plant buffer holds them.
    plants: Vec<FieldInstance>,
    /// Per kind, its plants placed.
    placed: Vec<u32>,
    /// The cells changed since [`Self::plants`] was laid out: a frame lays it out once, however many
    /// cells were placed or taken out before it ([`Self::settle`]).
    cells_changed: bool,
    /// The plants changed since the buffer was written.
    plants_changed: bool,
    /// A chunk's casters changed level since the shadow plan last asked ([`FoliageField::casters`]).
    cast_changed: bool,
    /// How many times [`Self::plants`] was laid out.
    repacks: u64,
    /// Whether a frame's draws past the cap were logged: once a field.
    warned: bool,
    /// The kinds as their meshes draw this frame.
    resolved: Vec<KindDraws>,
    /// The frame's grass ring, in metres: its grass kinds' draws fade toward it (M6 W15a).
    grass_ring: f32,
    // A frame's lists, kept for their allocations.
    listed: Vec<Listed>,
    groups: Vec<Group>,
    runs: Vec<Run>,
    blocks: Vec<FieldDrawBlock>,
    draws: Vec<FieldDraw>,
    /// The main view's draws, and each cascade's, in [`Self::draws`].
    main: Range<usize>,
    cascades: [Range<usize>; MAX_CASCADES],
    stats: FieldStats,
}

/// The field's GPU side.
struct FieldGpu {
    group_layout: wgpu::BindGroupLayout,
    layouts: FieldLayouts,
    plants: Option<wgpu::Buffer>,
    runs: Option<wgpu::Buffer>,
    blocks: Option<wgpu::Buffer>,
    /// Bytes between two draw blocks: the device's uniform offset alignment.
    block_stride: u64,
    group: Option<wgpu::BindGroup>,
    /// The renderer's buffers the group binds (foliage's material blocks and the wind): it is made
    /// again when one is replaced, as when one of the field's own is.
    bound: Option<(wgpu::Buffer, wgpu::Buffer)>,
    /// The draw blocks' bytes, kept for their allocation.
    staging: Vec<u8>,
    /// The pipelines built, and the generation of the renderer's pipelines they were built from.
    pipelines: Vec<((PositionFormat, FieldPiece), wgpu::RenderPipeline)>,
    generation: u32,
}

/// The field's pipelines a warm-up built (M6 G2b), and the generation of the mesh pipelines they were
/// built for.
pub(crate) struct WarmedField {
    generation: u32,
    built: Vec<((PositionFormat, FieldPiece), wgpu::RenderPipeline)>,
}

/// The pieces a format's field pipelines are, for `pipelines`' tier: the main pass's, the scene
/// prepass's where it is read and the casters' where shadows are on, each opaque and alpha-tested.
fn pieces(pipelines: &Pipelines) -> impl Iterator<Item = FieldPiece> + use<> {
    let (prepass, casters) = (pipelines.reads_scene_prepass(), pipelines.casts_shadows());
    Coverage::DEPTH_WRITING.into_iter().flat_map(move |coverage| {
        let prepass = prepass.then_some(FieldPiece::Prepass(coverage));
        let caster = casters.then_some(FieldPiece::Caster(coverage));
        [Some(FieldPiece::Surface(coverage)), prepass, caster].into_iter().flatten()
    })
}

/// A cascade's test of a world-space sphere: whether its fit holds it.
type HoldsSphere<'a> = &'a dyn Fn(&Sphere) -> bool;

/// What a frame culls by, once its kinds are resolved: the main view's frustum and camera, and each
/// cascade drawn as a test of a world-space sphere.
struct CullFrame<'a> {
    frustum: Frustum,
    eye: Vec3,
    settings: FieldSettings,
    /// A camera cut: levels are chosen afresh.
    cut: bool,
    cascades: [Option<HoldsSphere<'a>>; MAX_CASCADES],
}

/// Group 2's bindings for the field's pipelines (`foliage.wgsl`): foliage's material blocks (1) and
/// the wind (2), as foliage's scene group binds them, then the draw block (3), the runs (4) and the
/// plants (5).
pub(crate) fn group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::ShaderStages as S;
    let buffer = |binding, visibility, ty, dynamic, size: usize| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: dynamic,
            min_binding_size: std::num::NonZeroU64::new(size as u64),
        },
        count: None,
    };
    let storage = wgpu::BufferBindingType::Storage { read_only: true };
    let uniform = wgpu::BufferBindingType::Uniform;
    let entries = [
        buffer(1, S::VERTEX_FRAGMENT, storage, false, 0),
        buffer(FOLIAGE_WIND_BINDING, S::VERTEX, uniform, false, size_of::<WindBuffer>()),
        buffer(3, S::VERTEX, uniform, true, size_of::<FieldDrawBlock>()),
        buffer(4, S::VERTEX, storage, false, size_of::<Run>()),
        buffer(5, S::VERTEX, storage, false, size_of::<FieldInstance>()),
    ];
    let label = Some("foliage field");
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label, entries: &entries })
}

impl FieldLists {
    /// Places `chunks` as cell `cell`, replacing what it held; whether the plants of a kind that
    /// casts changed, which leaves the kept cascades' maps stale. Laid out at the next [`Self::settle`].
    fn place(&mut self, cell: [i32; 2], chunks: &[FieldChunk<'_>]) -> Result<bool, FieldError> {
        let mut placed = Cell::default();
        for (index, chunk) in chunks.iter().enumerate() {
            if chunk.kind as usize >= self.kinds.len() {
                return Err(FieldError::NoKind { chunk: index, kind: chunk.kind, kinds: self.kinds.len() });
            }
            let finite = chunk.roots_min.is_finite() && chunk.roots_max.is_finite();
            if !finite || chunk.roots_min.cmpgt(chunk.roots_max).any() {
                return Err(FieldError::BadBox { chunk: index });
            }
            let local = placed.plants.len() as u32;
            placed.plants.extend_from_slice(chunk.instances);
            let count = chunk.instances.len() as u32;
            let roots = (chunk.roots_min, chunk.roots_max);
            let (held, cast) = (None, None);
            placed.chunks.push(Chunk { kind: chunk.kind, roots, local, first: local, count, held, cast });
        }
        let others: usize =
            self.cells.iter().filter(|(at, _)| **at != cell).map(|(_, held)| held.plants.len()).sum();
        let max = u64::from(u32::MAX) / size_of::<FieldInstance>() as u64;
        if (others + placed.plants.len()) as u64 > max {
            return Err(FieldError::TooManyPlants { max });
        }
        let old = self.cells.insert(cell, placed);
        self.cells_changed = true;
        let (kinds, new) = (&self.kinds, &self.cells[&cell]);
        Ok(match old {
            Some(old) => !Self::cast_plants(kinds, &old).eq(Self::cast_plants(kinds, new)),
            None => Self::cast_plants(kinds, new).next().is_some(),
        })
    }

    /// Takes cell `cell` out: `None` if it held none, else whether it held plants of a kind that casts.
    fn remove(&mut self, cell: [i32; 2]) -> Option<bool> {
        let removed = self.cells.remove(&cell)?;
        self.cells_changed = true;
        Some(Self::cast_plants(&self.kinds, &removed).next().is_some())
    }

    /// A cell's chunks of a kind that casts, with their plants: what its shadows are drawn from.
    fn cast_plants<'a>(
        kinds: &'a [FieldKind],
        cell: &'a Cell,
    ) -> impl Iterator<Item = (u32, (Vec3, Vec3), &'a [FieldInstance])> + 'a {
        let casts = |chunk: &&Chunk| chunk.count > 0 && kinds[chunk.kind as usize].casts_shadows;
        let plants = |chunk: &Chunk| &cell.plants[chunk.local as usize..(chunk.local + chunk.count) as usize];
        cell.chunks.iter().filter(casts).map(move |chunk| (chunk.kind, chunk.roots, plants(chunk)))
    }

    /// Lays the plants out again if a cell changed since they last were.
    fn settle(&mut self) {
        if self.cells_changed {
            self.repack();
        }
    }

    /// Lays every cell's plants out one after another, as the buffer will hold them.
    fn repack(&mut self) {
        self.plants.clear();
        self.placed.clear();
        self.placed.resize(self.kinds.len(), 0);
        for cell in self.cells.values_mut() {
            let offset = self.plants.len() as u32;
            for chunk in &mut cell.chunks {
                chunk.first = offset + chunk.local;
                self.placed[chunk.kind as usize] += chunk.count;
            }
            self.plants.extend_from_slice(&cell.plants);
        }
        self.repacks += 1;
        (self.cells_changed, self.plants_changed) = (false, true);
    }

    /// Starts a frame: no draws, and the counts of what the field holds.
    fn begin(&mut self) {
        let repacks = self.repacks;
        self.settle();
        self.draws.clear();
        self.runs.clear();
        self.blocks.clear();
        self.main = 0..0;
        self.cascades = std::array::from_fn(|_| 0..0);
        self.stats = FieldStats {
            kinds: self.kinds.len() as u32,
            cells: self.cells.len() as u32,
            chunks: self.cells.values().map(|cell| cell.chunks.len() as u32).sum(),
            plants: self.plants.len() as u32,
            resident_bytes: self.stats.resident_bytes,
            repacks: (self.repacks - repacks) as u32,
            ..FieldStats::default()
        };
    }

    /// A frame that doesn't draw the field: every chunk forgets its level.
    fn forget_levels(&mut self) {
        for chunk in self.cells.values_mut().flat_map(|cell| cell.chunks.iter_mut()) {
            chunk.held = None;
            self.cast_changed |= chunk.cast.take().is_some();
        }
    }

    /// Culls the chunks against the main view and each cascade of `frame`, choosing their levels,
    /// and lists the draws, with [`Self::resolved`] set for the frame.
    fn cull(&mut self, frame: &CullFrame<'_>) {
        let (eye, settings) = (frame.eye, frame.settings);
        self.grass_ring = settings.grass_ring as f32;
        self.listed.clear();
        for chunk in self.cells.values_mut().flat_map(|cell| cell.chunks.iter_mut()) {
            self.stats.chunks_tested += 1;
            let kind = &self.resolved[chunk.kind as usize];
            let (min, max) = (chunk.roots.0 - kind.reach, chunk.roots.1 + kind.reach);
            let distance = eye.clamp(min, max).distance(eye);
            let drawable = kind.format.is_some() && chunk.count > 0;
            if !drawable || frame.frustum.excludes_box(min, max) {
                self.stats.chunks_culled += 1;
                chunk.held = None;
            } else {
                let held = if frame.cut { None } else { chunk.held };
                let level = settings.level(distance, kind.levels.len(), held);
                chunk.held = Some(level);
                self.stats.chunks_drawn += 1;
                self.stats.plants_by_level[usize::from(level)] += chunk.count;
                let (first, count, near) = (chunk.first, chunk.count, distance.to_bits());
                self.listed.push(Listed { level, kind: chunk.kind, first, count, near });
            }
            // The level its plants cast at in every cascade: the main view's, or by distance.
            let cast = (drawable && self.kinds[chunk.kind as usize].casts_shadows)
                .then(|| chunk.held.unwrap_or_else(|| settings.level(distance, kind.levels.len(), None)));
            self.cast_changed |= chunk.cast.is_some() && cast != chunk.cast;
            chunk.cast = cast;
        }
        let start = self.draws.len();
        let over = self.list_draws(settings.max_draws, None);
        self.main = start..self.draws.len();
        self.stats.draws = self.main.len() as u32;
        self.stats.draws_over_cap = over;

        // Each cascade drawn: the kinds that cast, at the main view's level or by distance.
        for (index, holds) in frame.cascades.iter().enumerate() {
            let Some(holds) = holds else { continue };
            self.listed.clear();
            for chunk in self.cells.values().flat_map(|cell| cell.chunks.iter()) {
                let kind = &self.resolved[chunk.kind as usize];
                if kind.format.is_none() || chunk.count == 0 {
                    continue;
                }
                let (min, max) = (chunk.roots.0 - kind.reach, chunk.roots.1 + kind.reach);
                let sphere = Sphere { center: (min + max) * 0.5, radius: (max - min).length() * 0.5 };
                if !holds(&sphere) {
                    continue;
                }
                if !self.kinds[chunk.kind as usize].casts_shadows {
                    self.stats.casters_left_out += 1;
                    continue;
                }
                let Some(level) = chunk.cast else { continue };
                self.stats.caster_chunks += 1;
                let near = eye.clamp(min, max).distance(eye).to_bits();
                self.listed.push(Listed {
                    level,
                    kind: chunk.kind,
                    first: chunk.first,
                    count: chunk.count,
                    near,
                });
            }
            let start = self.draws.len();
            self.stats.caster_draws_over_cap += self.list_draws(settings.max_draws, Some(settings.proxies));
            self.cascades[index] = start..self.draws.len();
            self.stats.caster_draws += self.cascades[index].len() as u32;
        }
        let over = self.stats.draws_over_cap + self.stats.caster_draws_over_cap;
        if over > 0 && !std::mem::replace(&mut self.warned, true) {
            tracing::warn!(
                main = self.stats.draws_over_cap,
                cascades = self.stats.caster_draws_over_cap,
                cap = settings.max_draws,
                "the foliage field lists more draws than the tier's cap: the farthest groups are left out \
                 (logged once)"
            );
        }
    }

    /// Turns [`Self::listed`] into draws, at most `cap` of them: one a kind, level and submesh, over
    /// its chunks' plants merged into runs. Finest levels first, and within a level the groups
    /// nearest the eye first (by their nearest chunk), so the cap leaves out the coarsest and, of
    /// those, the farthest. `proxies` is `None` for the main view and, for a cascade's list, whether
    /// proxies are on: then a kind with a canopy proxy draws its opaque submeshes and its proxy
    /// instead of its cut-out ones. Returns how many were left out.
    fn list_draws(&mut self, cap: u32, proxies: Option<bool>) -> u32 {
        self.listed.sort_unstable();
        self.groups.clear();
        let mut at = 0;
        while at < self.listed.len() {
            let Listed { level, kind, .. } = self.listed[at];
            let end =
                at + self.listed[at..].iter().take_while(|l| l.level == level && l.kind == kind).count();
            let near = self.listed[at..end].iter().map(|listed| listed.near).min().unwrap_or(0);
            self.groups.push((level, near, at..end));
            at = end;
        }
        self.groups.sort_unstable_by_key(|(level, near, at)| (*level, *near, at.start));
        let (mut made, mut over) = (0u32, 0u32);
        for index in 0..self.groups.len() {
            let (level, _, ref range) = self.groups[index];
            let (at, end) = (range.start, range.end);
            let kind = self.listed[at].kind;
            let first_run = self.runs.len() as u32;
            let mut before = 0u32;
            for listed in &self.listed[at..end] {
                // A chunk right after the last run's plants extends it.
                let extends = self.runs.len() as u32 > first_run
                    && self.runs.last().is_some_and(|run| run[0] + (before - run[1]) == listed.first);
                if !extends {
                    self.runs.push([listed.first, before]);
                }
                before += listed.count;
            }
            let run_count = self.runs.len() as u32 - first_run;
            let resolved = &self.resolved[kind as usize];
            let submeshes = resolved.levels.get(usize::from(level)).map_or(&[][..], Vec::as_slice);
            let proxy = resolved.proxy.filter(|_| proxies == Some(true));
            match (proxies, proxy) {
                (None, _) => {}
                (Some(_), Some(_)) => self.stats.proxy_casters += before,
                (Some(_), None) => self.stats.card_casters += before,
            }
            let kept =
                submeshes.iter().filter(|submesh| proxy.is_none() || submesh.coverage == Coverage::Opaque);
            for submesh in kept.chain(proxy.as_ref()) {
                if made == cap {
                    over += 1;
                    continue;
                }
                made += 1;
                let block = self.blocks.len() as u32;
                self.blocks.push(FieldDrawBlock {
                    position_offset: resolved.dequantize.position_offset,
                    material: submesh.slot,
                    position_scale: resolved.dequantize.position_scale,
                    first_run,
                    uv_transform: resolved.dequantize.uv_transform,
                    run_count,
                    ring: if self.kinds[kind as usize].ring_grass { self.grass_ring } else { 0.0 },
                    fade: GRASS_FADE,
                    pad: 0,
                });
                self.draws.push(FieldDraw {
                    block,
                    format: resolved.format.expect("only drawable kinds are listed"),
                    coverage: submesh.coverage,
                    material: submesh.material,
                    first_vertex: resolved.first_vertex,
                    foliage: resolved.foliage,
                    indices: submesh.indices.0..submesh.indices.0 + submesh.indices.1,
                    plants: before,
                    level,
                });
            }
        }
        over
    }
}

impl FoliageField {
    pub(crate) fn new(device: &wgpu::Device, layouts: &Layouts) -> Self {
        let group_layout = layouts.field.clone();
        let materials = &layouts.materials[MaterialFamily::Foliage.index()];
        let pipeline_layout = |label, frame: Option<&wgpu::BindGroupLayout>| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[frame, Some(&layouts.view), Some(&group_layout), Some(materials)],
                immediate_size: 0,
            })
        };
        let field_layouts = FieldLayouts {
            surfaces: pipeline_layout("foliage field", Some(layouts.frame(FrameGroup::World))),
            casters: pipeline_layout("foliage field shadow caster", None),
        };
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment.max(1));
        let block_stride = (size_of::<FieldDrawBlock>() as u64).next_multiple_of(alignment);
        Self {
            lists: FieldLists::default(),
            gpu: FieldGpu {
                group_layout,
                layouts: field_layouts,
                plants: None,
                runs: None,
                blocks: None,
                block_stride,
                group: None,
                bound: None,
                staging: Vec::new(),
                pipelines: Vec::new(),
                generation: 0,
            },
        }
    }

    /// Sets the kinds a zone's cells name, checked against `meshes`, and takes out every cell.
    pub(crate) fn set_kinds(
        &mut self,
        kinds: &[FieldKind],
        meshes: &MeshPool,
        materials: &[MaterialRecord],
    ) -> Result<(), FieldError> {
        for (index, kind) in kinds.iter().enumerate() {
            if !meshes.is_current(kind.mesh) {
                return Err(FieldError::StaleMesh { kind: index });
            }
            let record = &meshes.records()[kind.mesh.index()];
            let mut resolved = KindDraws::default();
            resolve(record, materials, &mut resolved);
            if resolved.format.is_none() {
                return Err(FieldError::NotFoliage { kind: index });
            }
        }
        self.lists.kinds = kinds.to_vec();
        self.lists.cells.clear();
        self.lists.repack();
        Ok(())
    }

    /// Places `chunks` as cell `cell`, replacing what it held; whether the plants of a kind that
    /// casts changed. The plants are laid out again once, at the next frame.
    pub(crate) fn place(&mut self, cell: [i32; 2], chunks: &[FieldChunk<'_>]) -> Result<bool, FieldError> {
        self.lists.place(cell, chunks)
    }

    /// Takes cell `cell` out: `None` if it held none, else whether it held plants of a kind that casts.
    pub(crate) fn remove(&mut self, cell: [i32; 2]) -> Option<bool> {
        self.lists.remove(cell)
    }

    /// Whether the field has kinds whose pipelines a frame may need.
    pub(crate) fn has_kinds(&self) -> bool {
        !self.lists.kinds.is_empty()
    }

    /// What the field casts into the cascades this frame, before the shadow plan keeps their maps
    /// by it (`enabled`, the tier's setting; `margin`, how far the frame's wind carries a mesh's
    /// vertices): whether it has plants placed of a kind that casts, whether any of them moves in
    /// the wind, and the cascades stale for the level changes the last frame found.
    pub(crate) fn casters(
        &mut self,
        enabled: bool,
        meshes: &MeshPool,
        margin: &dyn Fn(&MeshRecord) -> f32,
    ) -> FieldCasters {
        let lists = &mut self.lists;
        lists.settle();
        let changed = if std::mem::take(&mut lists.cast_changed) { u8::MAX } else { 0 };
        let mut casters = FieldCasters { changed, ..FieldCasters::NONE };
        if !enabled || self.gpu.pipelines.is_empty() {
            return casters;
        }
        for (kind, &plants) in lists.kinds.iter().zip(&lists.placed) {
            if !kind.casts_shadows || plants == 0 {
                continue;
            }
            casters.placed = true;
            let record = meshes.records().get(kind.mesh.index()).filter(|_| meshes.is_current(kind.mesh));
            casters.windy |= record.is_some_and(|record| margin(record) > 0.0);
        }
        casters
    }

    /// The position formats the kinds' meshes draw in, each once.
    pub(crate) fn kind_formats(&self, meshes: &MeshPool) -> Vec<PositionFormat> {
        let mut formats = Vec::new();
        for kind in &self.lists.kinds {
            let format = meshes.records().get(kind.mesh.index()).and_then(|record| match record.streams {
                MeshStreams::Slab { format, .. } => Some(format),
                MeshStreams::Deformable(_) => None,
            });
            if let Some(format) = format.filter(|format| !formats.contains(format)) {
                formats.push(format);
            }
        }
        formats
    }

    /// Builds the pipelines the kinds' meshes draw through that aren't built ([`Self::build_formats`]).
    /// Returns how many it built.
    pub(crate) fn build_pipelines(
        &mut self,
        device: &wgpu::Device,
        pipelines: &Pipelines,
        meshes: &MeshPool,
    ) -> u32 {
        let formats = self.kind_formats(meshes);
        self.build_formats(device, pipelines, &formats)
    }

    /// Builds the field's pipelines for meshes in `formats` that aren't built: for each, the main pass's,
    /// the scene prepass's where it is read and the casters' where shadows are on, each opaque and
    /// alpha-tested. New shader sources drop the old ones first. Returns how many it built.
    pub(crate) fn build_formats(
        &mut self,
        device: &wgpu::Device,
        pipelines: &Pipelines,
        formats: &[PositionFormat],
    ) -> u32 {
        if pipelines.field_generation() != self.gpu.generation {
            self.gpu.pipelines.clear();
            self.gpu.generation = pipelines.field_generation();
        }
        let mut built = 0;
        for &format in formats {
            for piece in pieces(pipelines) {
                if self.pipeline(format, piece).is_none() {
                    let pipeline = pipelines.build_field(device, &self.gpu.layouts, format, piece);
                    self.gpu.pipelines.push(((format, piece), pipeline));
                    built += 1;
                }
            }
        }
        built
    }

    /// The position formats it has every pipeline for, as `pipelines` would build them: what a tier's
    /// build builds for the new tier (M6 G2b).
    pub(crate) fn built_formats(&self, pipelines: &Pipelines) -> Vec<PositionFormat> {
        if pipelines.field_generation() != self.gpu.generation {
            return Vec::new();
        }
        PositionFormat::ALL
            .into_iter()
            .filter(|&format| pieces(pipelines).all(|piece| self.pipeline(format, piece).is_some()))
            .collect()
    }

    /// A warm-up's step for the field's pipelines in `formats` it lacks (M6 G2b), off the frame's thread:
    /// built from `pipelines` with `ambient`, the constants the mesh pipelines will have once the warm-up's
    /// own step is taken in, if they change. `None` if it has them all.
    pub(crate) fn warm(
        &self,
        device: &wgpu::Device,
        pipelines: &Pipelines,
        ambient: Option<&[(&'static str, f64)]>,
        formats: &[PositionFormat],
    ) -> Option<Step<WarmedField>> {
        let builder = pipelines.for_field(ambient);
        let held =
            if builder.field_generation() == self.gpu.generation { &self.gpu.pipelines[..] } else { &[] };
        let missing: Vec<(PositionFormat, FieldPiece)> = formats
            .iter()
            .flat_map(|&format| pieces(&builder).map(move |piece| (format, piece)))
            .filter(|key| !held.iter().any(|(built, _)| built == key))
            .collect();
        if missing.is_empty() {
            return None;
        }
        let (device, layouts) = (device.clone(), self.gpu.layouts.clone());
        Some(Box::new(move |_, cancel| {
            let mut built = Vec::with_capacity(missing.len());
            for (format, piece) in missing {
                if cancel.is_set() {
                    break;
                }
                built.push(((format, piece), builder.build_field(&device, &layouts, format, piece)));
            }
            WarmedField { generation: builder.field_generation(), built }
        }))
    }

    /// Takes in what [`Self::warm`] built, if it was built for the pipelines' generation now; else it was
    /// built for constants or sources since replaced, and what it lacks is built on first use.
    pub(crate) fn adopt(&mut self, warmed: WarmedField, pipelines: &Pipelines) {
        if warmed.generation != pipelines.field_generation() {
            return;
        }
        if self.gpu.generation != warmed.generation {
            self.gpu.pipelines.clear();
            self.gpu.generation = warmed.generation;
        }
        for (key, pipeline) in warmed.built {
            if self.pipeline(key.0, key.1).is_none() {
                self.gpu.pipelines.push((key, pipeline));
            }
        }
    }

    /// Takes `next`'s pipelines, built for the tier a tier change swaps in (M6 G2b), with the generation
    /// of the pipelines they were built from: the plants and buffers stay its own.
    pub(crate) fn take_pipelines(&mut self, next: &mut Self) {
        std::mem::swap(&mut self.gpu.pipelines, &mut next.gpu.pipelines);
        std::mem::swap(&mut self.gpu.generation, &mut next.gpu.generation);
        self.gpu.group = None;
        self.gpu.bound = None;
    }

    fn pipeline(&self, format: PositionFormat, piece: FieldPiece) -> Option<&wgpu::RenderPipeline> {
        self.gpu.pipelines.iter().find(|(key, _)| *key == (format, piece)).map(|(_, pipeline)| pipeline)
    }

    /// The pipelines built.
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.gpu.pipelines.len() as u32
    }

    /// Whether the last prepared frame draws the field in the main view.
    pub(crate) fn draws_main(&self) -> bool {
        !self.lists.main.is_empty()
    }

    pub(crate) fn stats(&self) -> FieldStats {
        self.lists.stats
    }

    /// Culls, chooses levels and lists the frame's draws, and writes what the GPU reads of them.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &FieldFrameInputs<'_>,
    ) {
        profiling::scope!("FoliageField::prepare");
        let stopwatch = sapphire_time::Stopwatch::start();
        let lists = &mut self.lists;
        lists.begin();
        let drawn = inputs.settings.enabled && !self.gpu.pipelines.is_empty();
        let Some((camera, size)) = inputs.camera.filter(|_| drawn) else {
            lists.forget_levels();
            return;
        };
        // Refilled in place, keeping each kind's lists' allocations.
        lists.resolved.resize_with(lists.kinds.len(), KindDraws::default);
        for (kind, resolved) in lists.kinds.iter().zip(&mut lists.resolved) {
            let record = inputs.meshes.records().get(kind.mesh.index());
            match record.filter(|_| inputs.meshes.is_current(kind.mesh)) {
                Some(record) => {
                    resolve(record, inputs.materials, resolved);
                    resolved.reach += (inputs.margin)(record);
                }
                None => resolved.format = None,
            }
        }
        let tests = inputs.cascades.map(|fit| fit.map(|fit| move |sphere: &Sphere| fit.holds(sphere)));
        let frame = CullFrame {
            // The main view's frustum, padded as the entities' is.
            frustum: Frustum::new(camera.proj * camera.view, size, PAD_PIXELS + 1.0),
            eye: camera.position,
            settings: inputs.settings,
            cut: inputs.cut,
            cascades: std::array::from_fn(|index| {
                tests[index].as_ref().map(|test| test as &dyn Fn(&Sphere) -> bool)
            }),
        };
        lists.cull(&frame);
        lists.stats.cull_time = stopwatch.elapsed();
        self.upload(device, queue, inputs);
    }

    /// Writes the plants (when they changed), the runs and the draw blocks, and binds them.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, inputs: &FieldFrameInputs<'_>) {
        let (lists, gpu) = (&mut self.lists, &mut self.gpu);
        if lists.draws.is_empty() {
            return;
        }
        let storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let plants: &[u8] = bytemuck::cast_slice(&lists.plants);
        let mut replaced = fit(device, &mut gpu.plants, "foliage field plants", plants.len() as u64, storage);
        if replaced || std::mem::take(&mut lists.plants_changed) {
            queue.write_buffer(gpu.plants.as_ref().expect("fitted"), 0, plants);
            lists.stats.plant_bytes_uploaded = plants.len() as u64;
        }
        let runs: &[u8] = bytemuck::cast_slice(&lists.runs);
        replaced |= fit(device, &mut gpu.runs, "foliage field runs", runs.len() as u64, storage);
        queue.write_buffer(gpu.runs.as_ref().expect("fitted"), 0, runs);
        let stride = gpu.block_stride as usize;
        let blocks = &mut gpu.staging;
        blocks.clear();
        blocks.resize(lists.blocks.len() * stride, 0);
        for (index, block) in lists.blocks.iter().enumerate() {
            let at = index * stride;
            blocks[at..at + size_of::<FieldDrawBlock>()].copy_from_slice(bytemuck::bytes_of(block));
        }
        let uniform = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
        replaced |= fit(device, &mut gpu.blocks, "foliage field draws", blocks.len() as u64, uniform);
        queue.write_buffer(gpu.blocks.as_ref().expect("fitted"), 0, blocks);
        lists.stats.resident_bytes =
            [&gpu.plants, &gpu.runs, &gpu.blocks].into_iter().flatten().map(wgpu::Buffer::size).sum();
        let bound = (inputs.foliage_materials, inputs.wind);
        let same = gpu.bound.as_ref().is_some_and(|(materials, wind)| (materials, wind) == bound);
        if gpu.group.is_some() && same && !replaced {
            return;
        }

        fn whole(buffer: &Option<wgpu::Buffer>) -> wgpu::BindingResource<'_> {
            buffer.as_ref().expect("fitted").as_entire_binding()
        }
        let block = wgpu::BufferBinding {
            buffer: gpu.blocks.as_ref().expect("fitted"),
            offset: 0,
            size: std::num::NonZeroU64::new(size_of::<FieldDrawBlock>() as u64),
        };
        // Made again when a buffer it binds was replaced.
        gpu.bound = Some((inputs.foliage_materials.clone(), inputs.wind.clone()));
        gpu.group = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("foliage field"),
            layout: &gpu.group_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 1, resource: inputs.foliage_materials.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: FOLIAGE_WIND_BINDING,
                    resource: inputs.wind.as_entire_binding(),
                },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Buffer(block) },
                wgpu::BindGroupEntry { binding: 4, resource: whole(&gpu.runs) },
                wgpu::BindGroupEntry { binding: 5, resource: whole(&gpu.plants) },
            ],
        }));
    }

    /// The field's draws in the frame's `view`, for recording.
    pub(crate) fn view(&self, view: FieldView) -> FieldPass<'_> {
        let range = match view {
            FieldView::Main | FieldView::Prepass => self.lists.main.clone(),
            FieldView::Cascade(index) => self.lists.cascades[index].clone(),
        };
        FieldPass { field: self, view, draws: &self.lists.draws[range] }
    }
}

/// Makes `buffer` hold at least `size` bytes (rounded up to a power of two, at least 256), replacing
/// it if it is smaller; whether it was replaced.
fn fit(
    device: &wgpu::Device,
    buffer: &mut Option<wgpu::Buffer>,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> bool {
    let size = size.max(256).next_power_of_two();
    if buffer.as_ref().is_some_and(|buffer| buffer.size() >= size) {
        return false;
    }
    *buffer = Some(device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        usage,
        mapped_at_creation: false,
    }));
    true
}

/// What a kind's mesh draws in the field, into `into` (whose lists it refills): its slab, foliage
/// stream and dequantization, and per level its submeshes of foliage materials with their coverage;
/// no format if it can't draw here (not a static mesh with a foliage stream, or no foliage submesh).
/// Its reach is its bounds' at the largest scale.
fn resolve(record: &MeshRecord, materials: &[MaterialRecord], into: &mut KindDraws) {
    into.format = None;
    into.proxy = None;
    let (MeshStreams::Slab { format, first_vertex }, Some(foliage)) = (&record.streams, record.foliage)
    else {
        return;
    };
    into.levels.resize_with(record.lods.len().min(LEVELS), Vec::new);
    for (submeshes, level) in record.lods.iter().zip(&mut into.levels) {
        level.clear();
        level.extend(submeshes.iter().filter(|submesh| submesh.index_count > 0).filter_map(|submesh| {
            let material = materials.get(submesh.material.handle.index())?;
            if material.family != MaterialFamily::Foliage {
                return None;
            }
            let (variant, _) = mesh_draw(material.family, material.flags, false, false)?;
            Some(KindSubmesh {
                indices: (submesh.first_index, submesh.index_count),
                material: submesh.material.handle,
                slot: submesh.material.slot,
                coverage: variant.coverage,
            })
        }));
    }
    // A canopy proxy draws opaque, in the leaves' material, which gives it its wind.
    into.proxy = record.proxy.and_then(|proxy| {
        let material = materials.get(proxy.material.handle.index())?;
        (material.family == MaterialFamily::Foliage && proxy.index_count > 0).then_some(KindSubmesh {
            indices: (proxy.first_index, proxy.index_count),
            material: proxy.material.handle,
            slot: proxy.material.slot,
            coverage: Coverage::Opaque,
        })
    });
    if into.levels.first().is_none_or(Vec::is_empty) {
        return;
    }
    into.format = Some(*format);
    into.first_vertex = *first_vertex;
    into.foliage = foliage;
    into.dequantize = record.dequantize;
    into.reach = (record.bounds.center.length() + record.bounds.radius) * MAX_SCALE;
}

/// Which of a frame's views a field pass draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldView {
    Main,
    Prepass,
    Cascade(usize),
}

/// A view's field draws, ready to record.
#[derive(Clone, Copy)]
pub(crate) struct FieldPass<'f> {
    field: &'f FoliageField,
    view: FieldView,
    draws: &'f [FieldDraw],
}

impl FieldPass<'_> {
    /// Whether it draws anything.
    pub(crate) fn is_empty(&self) -> bool {
        self.draws.is_empty() || self.field.gpu.group.is_none()
    }

    /// Records its draws into `pass`, binding group 2 (and, but in a
    /// cascade, the world's frame group, `frame`) and each draw's group 3 and streams, counting them in
    /// `draws`' counter. The index buffer and the view must be bound; afterwards groups 0 and 2 are the
    /// field's.
    pub(crate) fn record(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: Option<&wgpu::BindGroup>,
        draws: &MeshDraws<'_>,
    ) {
        let Some(group) = self.field.gpu.group.as_ref().filter(|_| !self.draws.is_empty()) else { return };
        if let Some(frame) = frame {
            pass.set_bind_group(0, frame, &[]);
        }
        let (kind, piece): (MeshPass, fn(Coverage) -> FieldPiece) = match self.view {
            FieldView::Main => (MeshPass::Field, FieldPiece::Surface),
            FieldView::Prepass => (MeshPass::FieldPrepass, FieldPiece::Prepass),
            FieldView::Cascade(_) => (MeshPass::FieldShadow, FieldPiece::Caster),
        };
        let meshes = draws.meshes;
        let mut counts = PassCounts::default();
        let mut bound: Option<(PositionFormat, Coverage)> = None;
        let mut material: Option<MaterialHandle> = None;
        for draw in self.draws {
            if bound != Some((draw.format, draw.coverage)) {
                let Some(pipeline) = self.field.pipeline(draw.format, piece(draw.coverage)) else { continue };
                draws.set_pipeline(pass, pipeline);
                bound = Some((draw.format, draw.coverage));
            }
            if material != Some(draw.material) {
                let Some(record) = draws.materials.get(draw.material.index()) else { continue };
                pass.set_bind_group(3, record.bind_group(), &[]);
                material = Some(draw.material);
            }
            let offset =
                u32::try_from(u64::from(draw.block) * self.field.gpu.block_stride).unwrap_or(u32::MAX);
            pass.set_bind_group(2, group, &[offset]);
            bind_streams(pass, meshes, kind, draw);
            pass.draw_indexed(draw.indices.clone(), 0, 0..draw.plants);
            counts.mesh_call(draw.plants, draw.indices.len() as u32, draw.level, false);
        }
        draws.counter.add(&counts);
    }
}

/// Binds the streams `kind` reads of `draw`'s mesh, from its first vertex.
fn bind_streams(pass: &mut wgpu::RenderPass<'_>, meshes: &MeshPool, kind: MeshPass, draw: &FieldDraw) {
    let slab = meshes.slab(draw.format);
    let vertex = u64::from(draw.first_vertex);
    let positions = slab.positions().slice(vertex * slab.position_stride()..);
    pass.set_vertex_buffer(slot::POSITIONS, positions);
    if kind.reads_previous() {
        pass.set_vertex_buffer(slot::PREVIOUS_POSITIONS, positions);
    }
    if kind.reads_shading() {
        let stride = size_of::<VertexShading>() as u64;
        pass.set_vertex_buffer(slot::SHADING, slab.shading().slice(vertex * stride..));
    }
    if kind.reads_surface() {
        let stride = size_of::<VertexSurface>() as u64;
        pass.set_vertex_buffer(slot::SURFACE, slab.surface().slice(vertex * stride..));
    }
    let foliage = u64::from(draw.foliage) * size_of::<VertexFoliage>() as u64;
    pass.set_vertex_buffer(slot::FOLIAGE, meshes.foliage_buffer().slice(foliage..));
}

#[cfg(test)]
mod tests;
