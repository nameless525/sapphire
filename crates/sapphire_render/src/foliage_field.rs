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
//! roots lie in one 16 m square, the ring's grass in one 8 m block of it, with the box around their
//! roots), placed and taken out a cell at a time ([`Renderer::place_field_cell`](crate::Renderer::place_field_cell),
//! [`Renderer::remove_field_cell`](crate::Renderer::remove_field_cell): what the stage calls with
//! the cells a zone's `CellHost::place_scatter` holds at their activation (M6 G2b), and the sandbox's
//! `--foliage field` stand and the tests). Every
//! placed plant lies in one storage buffer, each chunk's in a range of its own (M6 G2e, the `plants` module): a
//! cell placed again keeps the ranges of the chunks it held as they were, so a grass chunk's arrival writes its own
//! plants alone, and a chunk taken out frees its range and writes nothing. Only when a range finds no room is
//! every cell laid out again, one after another, and the buffer written whole. A frame's draws and the plants
//! they draw, in order, are the same wherever the ranges lie; only how the runs part can differ.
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
//!   A chunk of the ring's grass whose nearest root lies past the ring ([`FieldSettings::grass_ring`]) is left out
//!   too (M6 G11): the vertex stage would shrink every one of its plants to a point.
//! - **Levels, by chunk and kind:** a chunk draws its kind's mesh at the level its nearest point's
//!   distance from the camera reaches in [`FieldSettings::level_distances`], clamped to the levels
//!   the mesh has, with hysteresis: it goes coarser as soon as it is past a distance, and comes back
//!   finer only once within [`LEVEL_RETURN`] of it; a camera cut chooses afresh. A cascade draws a
//!   chunk at the main view's level for it (or by its distance, if the main view didn't draw it).
//! - **What a kept cascade holds of a chunk (M6 W28c):** each chunk keeps the cascades whose maps hold it and the level
//!   each was drawn with, as the shadow plan keeps an instance slot's. A change of its casting level (starting or
//!   stopping included) leaves stale only the kept maps it reaches, those whose map holds it otherwise and those whose
//!   fit holds it where the map lacks it, which the plan reads in `FieldCasters::changed` at the next frame; a map it
//!   doesn't reach would list the same chunks at the same levels, though in the wind it keeps their sway as last drawn.
//!   A chunk that starts casting inside a kept map's fit leaves it stale too, where before W28c (and with
//!   [`FieldSettings::cast_masks`] off) no change did, so a kept map lacked the chunk until drawn again for another
//!   reason. Off, any other change of a chunk that cast leaves every cascade stale, as before.
//! - **Canopy proxies in the cascades (M6 G3):** where the tier's [`FieldSettings::proxies`] is on,
//!   a kind whose mesh carries a canopy proxy (`Mesh::proxy`, a tree's foliage bake) casts it,
//!   opaque, in place of its alpha-tested submeshes at every level; its wood casts as itself. A
//!   crown's shadow is then a few soft hulls rather than every card's alpha test. Only into a cascade
//!   whose slice of the view begins [`FieldSettings::proxy_distance`] or farther from the eye (M6 line
//!   51; 20 m, the desktops' last cascade): on nearer receivers a hull's 80 triangles read as a hard
//!   polygon edge where the cards' shadow is dappled (the nature walk's path in a forest's shadow under
//!   a low sun), so a nearer cascade casts the cards, as the main view draws them.
//! - **One instanced draw a view, kind, level and submesh:** the chunks of a kind at a level make
//!   runs of the plant buffer (neighbouring chunks merged), listed with how many of the draw's
//!   plants come before each; `instance_index` counts from 0 across the draw, and the vertex stage
//!   finds its plant by halving the runs (`foliage.wgsl`'s `field_plant`). No first instance and no
//!   base vertex, so it draws on every backend the renderer does (the iOS Simulator has neither).
//!   Each draw's record is a uniform block at a dynamic offset. Draws past the tier's cap
//!   ([`FieldSettings::max_draws`]) are left out, coarsest first, and counted; in the main view a tree the cap
//!   has no room for draws as its impostors instead (M6 G2f, below).
//! - **Spot lights' tiles (M6 G2d):** each spot tile a frame draws lists the casting kinds' chunks
//!   whose boxes its view holds (`SpotFit::holds`), at the level they cast at in the cascades, always
//!   through their cards (a lamp's ground is a few metres off, where a canopy proxy's hull reads as a hard
//!   polygon, M6 line 51), and draws them after the instances; grass casts into
//!   none, and the phones have no spot shadows. Before the shadow plan, the field signs each chosen tile's
//!   casters (each chunk's cell, its placing and its casting level, and the casting
//!   kinds' texture turns), which the plan folds into the tile's signature: a plant arriving or leaving,
//!   changing level or casting through a changed texture draws the tile again, and a casting kind in the
//!   wind draws it every frame, as a windy instance does. Off with [`FieldSettings::spot_casters`].
//! - **Local lights on the per-object path (M6 G2d):** a plant has no instance slot, so each chunk the
//!   main view draws takes the four lights most influential on its box (the instances' rule, chosen again
//!   when the frame's lights change), each distinct list once in the list buffer after the instances'
//!   ([`Renderer`](crate::Renderer)'s `Lights`), and its runs carry the list's index, which the vertex
//!   stage passes on where an entity passes its slot. Chunks of different lists don't share a run. On
//!   the clustered path every run carries 0 and a pixel finds its lights by its cluster.
//! - **Texture coverage (M6 G2d):** the main view's draws and each cascade's, as last drawn, join the
//!   streamer's estimate (the `coverage` module), so a near plant's textures are raised as an entity's.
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
//! same transform does. On the per-object light path (Mobile-High and Mobile-Low), whose lists are by
//! instance slot, which a plant hasn't, its chunk takes a list (M6 G2d, below). Where the main pass may test
//! `Equal` against the scene prepass's depth ([`MainDepth::FromPrepass`](crate::MainDepth), M6 W28a) the field
//! builds each surface's `Equal` twin and its weathered twin's beside them, by the same vertex stage as its prepass
//! piece (`@invariant`), and a frame that draws it takes the prepass's depth where its tier and GPU do; a frame
//! whose main view draws something of it whose twin isn't built yet keeps its own (`FoliageField::main_lacks_twins`).
//!
//! # Impostors (M6 W16)
//!
//! A tree kind with an impostor atlas ([`FieldImpostor`], baked by the cook: 12 × 12 hemi-octahedral views of
//! its LOD0, albedo with coverage and surface) draws, where the tier's [`FieldSettings::impostors`] is on, a
//! camera-facing card a plant in its coarsest level's place: in the main view, past the last of the tier's
//! `level_distances`, with the levels' hysteresis. One instanced draw a kind (`foliage.wgsl`'s
//! `vs_foliage_impostor`, six vertices a plant, no vertex streams), its card the square of the sphere around
//! the mesh's bounds, blending the four views nearest the eye's direction and lit by foliage's light split
//! with the frame's key, ambient and fog, so it follows the hour. Impostors cast nothing (the kind's coarsest
//! level casts, its canopy proxy in the far cascades) and draw in no cascade. They draw in the scene prepass (M6
//! W28a, [`FieldSettings::impostor_prepass`]), where the main pass may test `Equal` (the desktops' Apple entry; not
//! Mobile-High, whose GTAO reads the prepass too), through a twin of their own, `vs_foliage_impostor_prepass` and
//! `fs_foliage_impostor_prepass`, the same card by the same expressions and the same coverage cut, writing the
//! atlas's normal and the card's velocity: so temporal AA, GTAO, the reflections' trace and the rain see far trees,
//! and the main pass may test them `Equal`, through the impostor's `Equal` twin. The
//! switch from the last level to the impostor crossfades as a level switch does (below) where the tier's
//! [`FieldSettings::crossfade`] is on, the desktops, and pops on both phones, as their level switches do: the
//! impostor's own pipeline takes the same dither, and its cut is the impostor's one discard. Its pipelines (the
//! main pass's, its weathered twin where the frame wants it, and where the main pass may test `Equal` their
//! `Equal` twins and the prepass's: `ImpostorPiece`) are built with the field's when a kind set has an atlas, and never otherwise. An atlas's views start at the
//! tier's top (M6 W16b: Desktop-Low's from half the desktop cook's side), and a tier change gives the kinds'
//! atlases again from the new one ([`Renderer::set_field_atlases`](crate::Renderer::set_field_atlases)), keeping
//! the plants and building nothing.
//!
//! **The faults of distance (M6 W16d):** past its finest level the drawn ground is a coarser level's, which on a
//! convex rise lies under the height field a tree's root stands on. So each card sinks, never rises, by its
//! instance's sink byte ([`impostor_sink`]: the cook's bound of the coarse levels' error under its root, by grid)
//! read at the coarsest grid the terrain draws at its distance ([`crate::terrain::TerrainSettings::sink_grid`],
//! carried in the impostor draw's block): no card stands above the drawn ground, and a tree on flat ground or on a
//! hollow's floor doesn't sink. No draw is added. Each atlas's sampler is held to the last level whose view's cell
//! is 8 texels or more ([`FieldImpostor::held_level`]), down to which the bake filters each cell alone and keeps its
//! coverage, so a far crown neither thins nor takes its neighbouring views' texels.
//!
//! **Under the cap (M6 G2f):** where the main view lists more draws than the cap and a kind there has an atlas
//! ([`FieldSettings::cap_impostors`], every tier's), the impostor draws are kept first, a draw a kind, and the cap
//! cuts its list (finest and nearest first; within a level, the kinds with an atlas last, since they have
//! somewhere to go) at the latest place where the groups before the cut and the impostor draws fit: past the cut, a kind with an atlas draws its chunks as its impostors (each still holding and casting
//! its own level), and the rest share what is left, the coarsest left out first. So Mobile-Low's 40 draws, full on
//! the forest walk, never leave the far trees out: the horizon stays, at the cost of trees nearer than the switch
//! past the cut drawing as impostors. The cut holds as it moves: a group that joined the frame before ranks after
//! the other levels and comes back only with room for it twice. The cascades' cap is as before: impostors cast
//! nothing.
//!
//! # Previews and crossfades (M6 G2c)
//!
//! - **A preview (G7's foliage pane):** [`FieldPreview`], an editor's override and not a tier
//!   setting ([`Renderer::set_field_preview`](crate::Renderer::set_field_preview)), forces every
//!   chunk's level, clamped to its kind's last (a tree drawn as impostors has the tier's levels, its
//!   last the impostor's), in the main view and the cascades alike, and can
//!   draw the main view as the far cascades cast it: a kind with a canopy proxy as its opaque submeshes
//!   and its proxy, in place of its cut-out cards. The cascades' lists and counters are the tier's
//!   whatever the preview. A preview's view stands still (the editor steps no clock), so it never
//!   crossfades, and shows each chunk's level steady, as a capture does.
//! - **A crossfade:** where the tier's [`FieldSettings::crossfade`] is on, a chunk whose main-view
//!   level switches draws both levels for [`CROSSFADE_SECONDS`], each through its kind's
//!   alpha-tested variants under complementary halves of a 4 × 4 ordered dither (its draws'
//!   crossfade word, `fade_words`), so the two levels cover each pixel once, in the main pass and
//!   the scene prepass where the level or impostor draws there, and
//!   the incoming one's share grows in 15 steps. Steady chunks keep
//!   the opaque variants and their hidden-surface removal, and the fade needs no pipeline of its
//!   own. A cut, a cull, a forced level, a still preview or the tier's crossfade off ends a fade,
//!   and so does a frame where the tier's cap would leave out a fading draw, so the cap never
//!   parts a fade's two levels (`fades_over_cap`). The cascades cast the main view's level, and
//!   pop.
//!
//! # Its pipelines, and what it can't yet do
//!
//! The debug views' replays don't know the field. Its pipelines are the pipeline inventory's
//! `foliage_field` entry (M6 G2b): a warm-up builds them off the frame for the foliage-family
//! position formats the inventory names, which a zone with foliage declares; a tier change builds
//! the formats it held in its own build and swaps them in, keeping the plants; and a kind set whose
//! format nothing built builds it on the frame thread, as a first use. Rocks stay zone props: the
//! field draws foliage-family meshes alone.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::time::Duration;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};
use sapphire_assets::material::MaterialFamily;
use sapphire_assets::mesh::{PositionFormat, VertexFoliage, VertexShading, VertexSurface};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::bounds::Sphere;
use crate::counts::PassCounts;
use crate::coverage::{FieldRead, FieldReads};
use crate::draw::MeshDraws;
use crate::foliage::WindPush;
use crate::frame::CameraData;
use crate::grass_trail::{self, GrassTrail, GrassTrailSettings, TrailArea, TrailRead, trail_shift};
use crate::lights::{ObjectLightList, RoomLights, choose_lights};
use crate::materials::MaterialRecord;
use crate::mesh_pool::{MeshPool, MeshRecord, MeshStreams};
use crate::pipelines::{
    Coverage, FOLIAGE_WIND_BINDING, FieldLayouts, FieldPiece, FieldWarm, FrameGroup, ImpostorPiece, Layouts,
    MeshPass, Pipelines, mesh_draw, slot,
};
use crate::shader_builds::{Cancel, Step};
use crate::shadows::fit::CascadeFit;
use crate::shadows::plan::{BalancedHalves, FieldCasters};
use crate::shadows::region::CasterRegions;
use crate::shadows::spots::{Signature, SpotFit};
use crate::shadows::{MAX_CASCADES, MAX_SPOT_SHADOWS};
use crate::snow_press::PressInputs;
use crate::terrain::TerrainFrame;
use crate::view_cull::{Frustum, PAD_PIXELS};
use crate::wind::WindBuffer;
use crate::{CharacterInstance, MainDepth, MaterialHandle, MeshHandle, WindField};

mod plants;

use plants::PlantBuffer;

/// The smallest scale a plant takes: its scale byte 0 (`sapphire_zone::foliage::MIN_SCALE`).
pub const MIN_SCALE: f32 = 0.5;
/// The largest: its scale byte 255, what culling grows a chunk by.
pub const MAX_SCALE: f32 = 2.0;
/// A chunk comes back a level finer once its distance is within this share of the level's switch.
pub const LEVEL_RETURN: f32 = 0.9;
/// The levels a field draw can choose among.
const LEVELS: usize = crate::counts::MESH_LEVELS;
/// A run table's bucket (M6 W28e, [`FieldVertex::runs`]): a draw's plants by sixty-four, each bucket naming the
/// runs its plants lie in (`foliage.wgsl`'s `FIELD_BUCKET_SHIFT`).
pub(crate) const BUCKET: u32 = 64;
/// A draw block's [`FieldDrawBlock::buckets`] where it has no table (`foliage.wgsl`'s `FIELD_NO_TABLE`).
pub(crate) const NO_TABLE: u32 = u32::MAX;
/// The most runs a draw's table can name: a bucket's word holds a run's place among the draw's in 16 bits.
const TABLE_RUNS: u32 = 1 << 16;
/// The fewest runs a draw's table is written for (M6 W28e): halving two takes one step, as the table's lookup does.
const TABLE_FROM: u32 = 3;
/// How long a chunk's level switch crossfades, in seconds (M6 G2c).
pub const CROSSFADE_SECONDS: f64 = 0.25;
/// [`FieldSettings::proxy_distance`] on every tier (M6 line 51): under the desktops' last cascade's start (31.7 m on
/// Desktop-High and 27.0 m on Desktop-Low from the game camera's 5 cm near plane, 28.9 and 24.5 m from a cut-in's
/// 2 cm, as the shadow plan fits them) and G3's 30 m bound, over every nearer cascade's (14.0 m and less) and the
/// phones' last (6.3 m on Mobile-High and 5.1 m on Mobile-Low from the game camera, 5.8 and 4.7 m from a cut-in).
pub const PROXY_DISTANCE: u32 = 20;
/// The crossfade's dither: a 4 × 4 ordered dither's 16 ranks, `foliage.wgsl`'s `field_fade_rank`.
pub(crate) const FADE_RANKS: u32 = 16;
/// A fade word's flag for the level fading out, which covers the ranks at or past its step; the
/// incoming level's word is its step alone, covering the ranks below it. A steady draw's word is 0.
pub(crate) const FADE_OUT: u32 = 1 << 8;

/// The step a crossfade `t` of the way through shows, the ranks the incoming level covers (1 to 15,
/// rounded), or `None` before it starts or once it is over.
#[must_use]
pub(crate) fn fade_step(t: f64) -> Option<u32> {
    let step = (t * f64::from(FADE_RANKS)).round() as u32;
    (0.0..1.0).contains(&t).then(|| step.clamp(1, FADE_RANKS - 1))
}

/// A fading chunk's fade words at `step`: its incoming level's draws', then its outgoing level's.
#[must_use]
pub(crate) fn fade_words(step: u32) -> (u32, u32) {
    (step, step | FADE_OUT)
}

/// The level a listed chunk drawn as impostors takes (M6 W16): past every mesh level, so its draws rank last (the
/// main view's cap keeps them first all the same where [`FieldSettings::cap_impostors`] is on, M6 G2f).
const IMPOSTOR_LEVEL: u8 = LEVELS as u8;

/// Views a side of an impostor atlas (`sapphire_pipeline::bake::foliage::impostor::VIEWS`).
const IMPOSTOR_VIEWS: u32 = 12;

/// How far an impostor tree's card sinks, in metres, its instance's sink byte `byte` (M6 W16d,
/// `sapphire_zone::foliage::sink`) read at `distance` metres from the eye across the ground, where the terrain's
/// coarsest grid there is `grid_per_metre · distance` ([`crate::terrain::TerrainSettings::sink_grid`]):
/// `foliage.wgsl`'s `impostor_sink`, which a test holds to the cook's `sink_metres`.
#[must_use]
pub fn impostor_sink(byte: u8, distance: f32, grid_per_metre: f32) -> f32 {
    let step = f32::from(byte & 31) / 31.0;
    let knee = f32::from(2u16 << (byte >> 5));
    16.0 * step * step * (grid_per_metre * distance / knee).min(1.0)
}

/// One plant: its root and its packed yaw, scale, tint and sink, byte for byte the cooked
/// `sapphire_zone::foliage::ScatterInstance` (a cooked set's instances cast to these).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct FieldInstance {
    /// Its root, in metres in the world.
    pub position: [f32; 3],
    /// Yaw in bits 0 to 7, scale in 8 to 15, tint in 16 to 23, an impostor tree's sink in 24 to 31 (M6 W16d,
    /// [`impostor_sink`]).
    pub packed: u32,
}

const _: () = assert!(size_of::<FieldInstance>() == 16);

impl FieldInstance {
    /// A plant at `position`, packed from its four bytes.
    #[must_use]
    pub fn new(position: Vec3, yaw: u8, scale: u8, tint: u8, sink: u8) -> Self {
        Self { position: position.to_array(), packed: u32::from_le_bytes([yaw, scale, tint, sink]) }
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldKind {
    pub mesh: MeshHandle,
    /// Off for grass (G6b's blades), which casts no shadow on any tier.
    pub casts_shadows: bool,
    /// Placed about the camera out to [`FieldSettings::grass_ring`] (a zone's grass, M6 W15a): its
    /// plants shrink into the ground over the ring's last [`GRASS_FADE`] metres. Off for every
    /// other kind, grass placed otherwise among them (a stand's), which stands whole at any
    /// distance. Nothing refuses a kind both ring grass and casting: its casters wouldn't shrink
    /// (`vs_foliage_field_caster`), so it would cast whole in the band and, by chunks, past it. The
    /// zone never sets both.
    pub ring_grass: bool,
    /// A tree's impostor atlas (M6 W16): drawn in its coarsest level's place in the main view. `None` for
    /// cover, or a tree without one: its coarsest level draws.
    pub impostor: Option<FieldImpostor>,
    /// Hung by a wall stroke (M6 G10): its plants count as vines, and a tier with a
    /// [`FieldSettings::vine_reach`] draws them only that near, at their coarsest level.
    pub vine: bool,
    /// The palette its plants take in each of its mesh's first 16 material slots (`PALETTE_SLOTS`, M6 G4b,
    /// `sapphire_zone::CookedFoliageKind::palettes`), two bits a slot from the lowest: the place the kind's palette
    /// stands among that slot's material's palettes, 0 (its first) where the material doesn't hold it and past
    /// those slots. Each plant's tint byte picks one of the palette's tints (`foliage.wgsl`'s `foliage_tint`).
    pub palettes: u32,
}

/// The material slots [`FieldKind::palettes`] holds a palette for, two bits each:
/// `sapphire_zone::foliage::PALETTE_SLOTS`, which the renderer doesn't read: the stage's tests hold the two
/// readings equal.
const PALETTE_SLOTS: u32 = u32::BITS / 2;

impl FieldKind {
    /// The palette its mesh's material slot `slot` draws ([`Self::palettes`]).
    #[must_use]
    pub fn palette_of(&self, slot: u32) -> u32 {
        if slot < PALETTE_SLOTS { (self.palettes >> (2 * slot)) & 3 } else { 0 }
    }
}

/// A tree kind's impostor atlas (M6 W16, `sapphire_zone::foliage::ImpostorAtlas`) on the GPU: 12 × 12 views of its
/// LOD0 framed by the sphere around its mesh's bounds, from the tier's top (M6 W16b: Desktop-Low's from half the
/// desktop cook's side, the levels above never loaded).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldImpostor {
    /// The albedo with coverage, and the surface (octahedral normal, occlusion, depth), from their tops on the GPU.
    pub albedo: wgpu::TextureView,
    pub surface: wgpu::TextureView,
    /// Texels a side, of the cooked atlas's base: each view spans a twelfth of it, rounded down, at every level.
    pub size: u32,
    /// Both textures' bytes on the GPU.
    pub bytes: u64,
    /// The cooked levels above the views' tops, both textures' together (M6 W16b): 0 for a whole atlas.
    pub skipped: u32,
}

/// Texels a side of a view's cell at the last level an impostor's sampler reads (M6 W16d): past it a cell no
/// longer holds a tree, and its levels are a blur of the views'.
pub const IMPOSTOR_CELL_TEXELS: f32 = 8.0;

/// [`FieldImpostor::held_level`] of an atlas whose cooked base is `size` texels a side, its views' top `above`
/// levels under it.
fn held_level(size: u32, above: u32) -> u32 {
    let cell = (size / IMPOSTOR_VIEWS) as f32 / (1u64 << above.min(63)) as f32;
    let mut level = 0;
    while cell / (2u64 << level) as f32 >= IMPOSTOR_CELL_TEXELS {
        level += 1;
    }
    level
}

impl FieldImpostor {
    /// The last level of its views (counted from their top) its sampler reads (M6 W16d): the last whose cell is at
    /// least [`IMPOSTOR_CELL_TEXELS`] a side; 4 for the desktops' 2048² atlas (a cell of 170 texels, 10.6 there),
    /// 3 for Desktop-Low's and the phones' 1024².
    #[must_use]
    pub fn held_level(&self) -> u32 {
        held_level(self.size, self.skipped / 2)
    }

    /// Its sampler: trilinear and clamped, so a far card reads its atlas's filtered levels, and held to
    /// [`Self::held_level`], since the bake filters each view's cell alone and keeps its coverage only so far.
    fn sampler(&self, device: &wgpu::Device) -> wgpu::Sampler {
        device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("foliage impostor atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            lod_max_clamp: self.held_level() as f32,
            ..Default::default()
        })
    }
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
    /// It's its cell's far trees of its kind (M6 W16c), placed while the cell's own set isn't: drawn in the main
    /// view as its kind's impostors (its coarsest level where the tier draws none, or the kind has no atlas), past
    /// the cap's cut as the atlas kinds are, never cast, and with no light of its own.
    pub far: bool,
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
    #[error(
        "{given} atlases for {kinds} kinds, or kind {kind} gains or loses its atlas: that's a new kind set"
    )]
    OtherAtlases { given: usize, kinds: usize, kind: usize },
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
    /// How far from the eye, in whole metres, a cascade's slice of the view must begin for a kind to cast its
    /// canopy proxy into it (M6 line 51; the sandbox's `--tree-proxies <metres>`, `dev`): a nearer cascade's
    /// receivers see the proxy's hull as a hard polygon where the leaves' shadow is dappled, so the kind casts its
    /// cards there. [`PROXY_DISTANCE`] on every tier: the desktops' last cascade alone, and none of the phones'.
    /// 0 casts the proxies into every cascade, as G3 built them. A spot light's tile always takes the cards.
    #[serde(skip_serializing_if = "is_proxy_distance")]
    pub proxy_distance: u32,
    /// The grass ring's radius, in whole metres (M6 W15a): a zone's grass is placed in the chunks whose square
    /// comes nearer the camera than this, and none past it (0 places none, the sandbox's `--grass off`). 60,
    /// 45, 40 and 25 a tier.
    pub grass_ring: u32,
    /// How much of a zone's grass the ring grows, in percent (M6 G11): its terrain's cover and its rules say all of
    /// it, and a tier that grows less grows a share of the same clumps, each where it stands there. 100, and
    /// Mobile-Low's 50.
    #[serde(skip_serializing_if = "is_whole")]
    pub grass_density: u32,
    /// Whether the kinds that cast shadows cast into the spot lights' tiles too (M6 G2d, the sandbox's
    /// `--field-spot-casters`); off, into the cascades alone.
    pub spot_casters: bool,
    /// Whether a kind with an impostor atlas draws impostors in its coarsest level's place (M6 W16, the
    /// sandbox's `--tree-impostors`); off, its coarsest level draws, as G3 drew it.
    pub impostors: bool,
    /// Whether a chunk's level switch crossfades by dither over [`CROSSFADE_SECONDS`] (M6 G2c, the
    /// sandbox's `--field-crossfade`); off, it pops.
    pub crossfade: bool,
    /// Whether the main view's cap draws a tree it has no room for as its kind's impostors (M6 G2f, the sandbox's
    /// `--cap-impostors`, `dev`): where the view lists more than [`Self::max_draws`], the impostor draws are kept
    /// first and a kind with an atlas whose nearer level doesn't fit joins them, so a far tree is never left out.
    /// Off, the cap leaves out the coarsest first, impostors included, as before G2f. Every tier's is on.
    #[serde(skip_serializing_if = "is_on")]
    pub cap_impostors: bool,
    /// Whether a zone's far trees draw (M6 W16c, the sandbox's `--far-trees`, `dev`, the `tree-impostors` probe's arm
    /// without them): off, the field holds a cell's far chunks and draws none of them. Every tier's is on.
    #[serde(skip_serializing_if = "is_on")]
    pub far_trees: bool,
    /// Whether an impostor tree's card sinks by its ground's error (M6 W16d, the sandbox's `--impostor-sink`,
    /// `dev`, the `far-trees-sink` probe's arm pricing it): off, every card stands on its root, as before W16d. Every
    /// tier's is on.
    #[serde(skip_serializing_if = "is_on")]
    pub impostor_sink: bool,
    /// How near, in whole metres from the camera to a chunk's nearest point, a vine kind's chunks draw and
    /// cast, each at its coarsest level (M6 G10): Mobile-Low's 30. 0 (the default) draws vines as every other
    /// kind, at the level their distance chooses, as far as the field reaches. A preview's forced level (M6 G2c,
    /// the editor's) leaves near vines at their coarsest.
    #[serde(skip_serializing_if = "is_zero")]
    pub vine_reach: u32,
    /// Whether vine kinds draw at all (M6 G10, the sandbox's `--vines`, the `hanging-plants` probe's arms); off,
    /// the field holds their chunks and draws and casts none. Every tier's is on.
    #[serde(skip_serializing_if = "is_on")]
    pub vines: bool,
    /// Whether the grass ring's blades take the ground's colour as they shrink toward its edge (M6 G4b, the
    /// sandbox's `--grass-edge`, the edge's timed arms). Every tier's is on.
    #[serde(skip_serializing_if = "is_on")]
    pub grass_edge: bool,
    /// A tool's palette for every kind in place of its own (M6 G4b, the sandbox's `--foliage-palette`, `dev`): a
    /// material holding fewer takes its first. `None`, every tier's, draws each kind's own.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub palette: Option<u8>,
    /// Whether a chunk's change of casting level leaves stale only the kept cascades it reaches (M6 W28c, the sandbox's
    /// `--field-cast-masks`, any build, so a golden can pin it): those whose map holds it at another level, and those
    /// whose kept fit holds it where their map lacks it at its new one. Off, as before W28c, a change of a chunk that
    /// cast leaves every cascade stale and a chunk starting to cast leaves none, so a kept map lacks it until drawn
    /// again for another reason; on, it leaves stale the kept maps whose fit it starts casting in. Every tier's is on.
    #[serde(skip_serializing_if = "is_on")]
    pub cast_masks: bool,
    /// The field's vertex work (M6 W28e, the sandbox's `--field-vertex`, `dev`): each of its two halves draws the
    /// same positions for less, and off draws them as before W28e, which the `nature-field-vertex` probes price.
    /// Every tier's is [`FieldVertex::LEAN`].
    #[serde(skip_serializing_if = "FieldVertex::is_lean")]
    pub vertex: FieldVertex,
    /// Whether the grass ring draws its far clumps coarser (M6 G11c, the sandbox's `--grass-levels`, any build, so a
    /// golden can pin it): past about 20 and 40 m ([`GRASS_LEVELS`], each plant's switch moved by its hash within
    /// [`GRASS_LEVEL_BAND`]) a clump draws a half and then a third of its blades, grown across the ground about its
    /// root to keep its cover, and the ring's last [`GRASS_FADE`] metres thin its clumps by their hashes, each drawn
    /// whole or not at all, where off shrinks every blade toward its root (and its colour toward the ground's,
    /// G4b's edge, which a thinned clump doesn't take). It moves the look: off on every tier.
    #[serde(skip_serializing_if = "is_off")]
    pub grass_levels: bool,
    /// Whether impostor trees draw in the scene prepass, cut as the main pass cuts them (M6 W28a, the sandbox's
    /// `--impostor-prepass`, `dev`): so temporal AA, GTAO, the
    /// reflections' trace and the rain see far trees, and a frame that draws them may test `Equal` against the
    /// prepass's depth. Off, as before W28a, they draw in the main view alone and a frame drawing one keeps its own
    /// depth. Every tier's is on; it draws them only where the main pass may test `Equal` (the desktops' Apple
    /// entry), since only there is their prepass piece built: Mobile-High, whose GTAO reads the prepass, draws them
    /// in the main view alone, as before W28a (held for the maintainer: m6-plan's W28a row).
    #[serde(skip_serializing_if = "is_on")]
    pub impostor_prepass: bool,
}

/// The field's vertex work (M6 W28e, [`FieldSettings::vertex`]): two halves, each exact, so a plant's every vertex
/// stands where it stood before them in every pass and view, and every picture is the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct FieldVertex {
    /// Grass's interaction buffer is read only where a root lies inside its square (`grass_trail.wgsl`'s
    /// `trail_read`, an entity's and the field's): outside, it reads none, as the read's select gave. Off, every
    /// root loads a texel the select then drops.
    pub trail: bool,
    /// A draw's runs are found through its table by `BUCKET` (64) plants (`foliage.wgsl`'s `field_run`), which names
    /// the runs a bucket's plants lie in, so a vertex searches those alone. Off, it halves all of the draw's runs.
    pub runs: bool,
}

impl FieldVertex {
    /// Every tier's: the trail's reads and the run tables.
    pub const LEAN: Self = Self { trail: true, runs: true };
    /// None, as before M6 W28e.
    pub const SHIPPED: Self = Self { trail: false, runs: false };

    fn is_lean(&self) -> bool {
        *self == Self::LEAN
    }
}

impl Default for FieldVertex {
    fn default() -> Self {
        Self::LEAN
    }
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

fn is_whole(percent: &u32) -> bool {
    *percent == 100
}

fn is_proxy_distance(metres: &u32) -> bool {
    *metres == PROXY_DISTANCE
}

fn is_on(value: &bool) -> bool {
    *value
}

fn is_off(value: &bool) -> bool {
    !*value
}

impl Default for FieldSettings {
    /// Desktop-High's: on, levels from 40, 90 and 160 m, 150 draws, proxies cast into the cascades from 20 m,
    /// impostors past 160 m, grass to 60 m, the spot tiles cast into, switches crossfaded, and vines as far as the
    /// field reaches.
    fn default() -> Self {
        Self {
            enabled: true,
            level_distances: [40, 90, 160],
            max_draws: 150,
            proxies: true,
            proxy_distance: PROXY_DISTANCE,
            grass_ring: 60,
            grass_density: 100,
            impostors: true,
            spot_casters: true,
            crossfade: true,
            cap_impostors: true,
            far_trees: true,
            impostor_sink: true,
            vine_reach: 0,
            vines: true,
            grass_edge: true,
            palette: None,
            cast_masks: true,
            vertex: FieldVertex::LEAN,
            grass_levels: false,
            impostor_prepass: true,
        }
    }
}

impl FieldSettings {
    /// Checks the distances ascend from above 0, the cap is at least 1 and the grass a share from 1 to 100%.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        let distances = self.level_distances;
        let ascending = distances.windows(2).all(|pair| pair[0] < pair[1]);
        if distances[0] == 0 || !ascending {
            return Err(("foliage_field.level_distances", "must be positive and ascending"));
        }
        if self.max_draws == 0 {
            return Err(("foliage_field.max_draws", "must be at least 1"));
        }
        if !(1..=100).contains(&self.grass_density) {
            return Err(("foliage_field.grass_density", "must be 1 to 100 percent"));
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

/// An editor's preview of the field (M6 G2c, G7's foliage pane; see the [module docs](self)): not a
/// tier setting, so a capture or a game never has one unless it sets it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FieldPreview {
    /// Every chunk draws and casts this level, clamped to its kind's last, whatever its distance.
    pub level: Option<u8>,
    /// The main view draws each kind with a canopy proxy as the far cascades cast it (those past
    /// [`FieldSettings::proxy_distance`]): its opaque submeshes and its proxy, in place of its cut-out cards.
    pub proxies: bool,
    /// The view's clock stands still (an editor's viewport, which draws a few frames after each move
    /// without stepping its stage): a level switch never crossfades, so the view shows each chunk's
    /// level steady, as a capture does. [`Renderer::set_field_preview`](crate::Renderer::set_field_preview)
    /// sets it.
    pub still: bool,
}

impl FieldPreview {
    /// The level a chunk `distance` metres away draws at, of a mesh's `levels`: the forced one,
    /// clamped, or `settings`' by distance and hysteresis.
    fn level(self, settings: &FieldSettings, distance: f32, levels: usize, held: Option<u8>) -> u8 {
        match self.level {
            Some(level) => level.min(levels.clamp(1, LEVELS) as u8 - 1),
            None => settings.level(distance, levels, held),
        }
    }
}

/// Which view a list of draws is for, and whether its kinds with a canopy proxy draw it in place
/// of their cut-out submeshes: the cascades' choice is the tier's and is counted in
/// [`FieldStats`]; the main view's is a [`FieldPreview`]'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListView {
    Main { proxies: bool },
    Cascade { proxies: bool },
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
    /// Of those, the chunks crossfading between two levels, each drawn at both (M6 G2c), and the fades
    /// ended because the cap would have left out a fading draw, parting a chunk's two levels, or (M6 G2f) the
    /// frame was over the cap with a kind that draws impostors, whose cut no fading level joins.
    pub chunks_fading: u32,
    pub fades_over_cap: u32,
    /// The main view's plants drawn by level, LOD0 first.
    pub plants_by_level: [u32; LEVELS],
    /// The main view's draws, and those past the cap left out, whose plants draw nowhere: since M6 G2f a tree
    /// group past the cap's cut draws as its kind's impostors and isn't counted here (see
    /// [`Self::cap_impostors`]).
    pub draws: u32,
    pub draws_over_cap: u32,
    /// Over the cascades drawn: chunks that cast, chunks of kinds that cast no shadow left out,
    /// caster draws, and those past the cap left out.
    pub caster_chunks: u32,
    pub casters_left_out: u32,
    pub caster_draws: u32,
    pub caster_draws_over_cap: u32,
    /// Of [`Self::caster_draws`], those a balanced refit's second half drew as its first half listed them, through
    /// the group binding that frame's wind (M6 S1f).
    pub held_caster_draws: u32,
    /// Over the spot tiles drawn (M6 G2d): chunks that cast into them, their draws, and those past the
    /// cap left out (a tile's cap is a view's).
    pub spot_chunks: u32,
    pub spot_draws: u32,
    pub spot_draws_over_cap: u32,
    /// Over the cascades and spot tiles drawn (M6 G3): plants cast through their kind's canopy proxy,
    /// and plants cast with their leaf cards (a kind without a proxy, proxies off, a cascade nearer than
    /// [`FieldSettings::proxy_distance`] or a spot tile, M6 line 51).
    pub proxy_casters: u32,
    pub card_casters: u32,
    /// On the per-object light path (M6 G2d): the main view's chunks whose lights were chosen again, the
    /// distinct lists written for its chunks (the empty one included, which goes first whenever there's
    /// room), and its chunks lit by none for want of room in the list buffer.
    pub lights_chosen: u32,
    pub light_lists: u32,
    pub light_lists_over_room: u32,
    /// The vines the field holds (M6 G10: the plants of kinds a wall stroke hangs), and the main view's vines
    /// drawn, within the cap.
    pub vines: u32,
    pub vines_drawn: u32,
    /// The zone's far trees the field holds (M6 W16c: the cells' whose set it doesn't hold), and those the main view
    /// drew, as impostors or, where the tier draws none, at their kind's coarsest level.
    pub far_trees: u32,
    pub far_drawn: u32,
    /// The main view's plants drawn as impostors (M6 W16), and its impostor draws, within the cap.
    pub impostors: u32,
    pub impostor_draws: u32,
    /// Of those plants, the ones the main view's cap drew as impostors in the place of a nearer level it had no room
    /// for (M6 G2f, [`FieldSettings::cap_impostors`]).
    pub cap_impostors: u32,
    /// The kinds' impostor atlases' bytes on the GPU (M6 W16): resident while their kinds are set, from the tier's
    /// top (M6 W16b). Spec §3.4's row: 64 MiB on Desktop-High, 16 on the other tiers.
    pub atlas_bytes: u64,
    /// The cooked levels above those tops, every atlas's textures' together (M6 W16b): one a texture on Desktop-Low
    /// with the desktop cook, none elsewhere.
    pub atlas_levels_skipped: u32,
    /// The field's pipelines built.
    pub pipelines: u32,
    /// This frame's lay-outs of every cell's plants (0 or 1: only when an arrival's range found no room in
    /// the plant buffer, M6 G2e), and the plant bytes it wrote to the GPU (M6 W15a: the grass ring's chunks
    /// change cells every few frames as the eye moves).
    pub repacks: u32,
    pub plant_bytes_uploaded: u64,
    /// The ranges of the plant buffer this frame wrote (M6 G2e): one for a lay-out, else one for each run of
    /// neighbouring plants that arrived since the last frame that drew the field.
    pub plant_writes: u32,
    /// The plant buffer's free bytes between the plants it holds (M6 G2e): ranges chunks taken out left, until
    /// an arrival takes them or a lay-out closes them.
    pub plant_hole_bytes: u64,
    /// The runs of the plant buffer this frame's draws search, over every view (M6 G2e: a draw's chunks part
    /// into more runs where their ranges don't meet).
    pub runs: u32,
    /// The run tables written over every view (M6 W28e, [`FieldVertex::runs`]): one for each draw's group of runs
    /// with a table (three runs or more), which its draws share.
    pub run_tables: u32,
    /// Ring grass chunks whose ground colour the main view took from the terrain this frame (M6 G4d): each chunk
    /// once a terrain's turn, so 0 on most frames.
    pub grounds_taken: u32,
    /// The ring grass plants the main view left out of the chunks it drew, as rooted past the ring (M6 G11c): every
    /// one would shrink to its root in the vertex stage and draw nothing.
    pub ring_plants_left_out: u32,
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
    /// Its submesh's texel density, and the distance from the eye to its nearest chunk's box
    /// (the texture coverage's, M6 G2d).
    pub density: f32,
    pub near: f32,
    /// An impostor draw's kind (M6 W16): six vertices a plant through the impostor pipeline, its atlas's group
    /// at group 3; its block holds the kind's frame in its dequantization's place.
    pub impostor: Option<u32>,
    /// Its block's crossfade word: 0, or a crossfading chunk's level's ([`fade_words`]).
    pub crossfade: u32,
}

/// A field draw's record, `foliage.wgsl`'s `FieldDraw`: 80 bytes, at a dynamic offset (a stride of the device's
/// uniform offset alignment: 256 on macOS; where the alignment is smaller a block takes more than it did before the
/// palette's word). An impostor draw's (M6 W16) holds its frame's centre in `position_offset`, and its radius and a
/// view's share of the atlas's side in `position_scale`'s x and y.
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
    /// 0, or a crossfading chunk's level's crossfade word ([`fade_words`]).
    pub crossfade: u32,
    /// Its kind's palette (by its mesh slot, [`FieldKind::palette_of`], M6 G4b).
    pub palette: u32,
    /// The frame's sink grid ([`FieldFrameInputs::sink_grid`]) for the main view's mesh draws of a kind whose
    /// impostors draw (an atlas, the tier's impostors on and no preview's forced level), whose runs' ramp shares
    /// sink its last mesh level toward its cards (M6 W16d); 0 for every other draw (an impostor draw carries it
    /// in `position_scale`'s z).
    pub sink_grid: f32,
    /// Its runs' table (M6 W28e, [`FieldVertex::runs`]): the first of its rows among the runs, each four buckets'
    /// words ([`bucket_word`]), which every draw of its group shares; [`NO_TABLE`] where it has none.
    pub buckets: u32,
    /// The wind volumes that may reach its plants (M6 Y1c): its chunks' [`Chunk::air`] together, bits 0 to 7 this
    /// frame's and 8 to 15 the last drawn frame's, so the vertex stage samples only those (`foliage_position`'s
    /// mask); 0 where none does, and then a frame without turbulence skips the local air.
    pub air: u32,
}

/// The band inside the grass ring's edge over which a grass kind's plants shrink into the ground,
/// in metres (M6 W15a): half a chunk. A chunk let go of holds none drawn whatever the band's width,
/// since the ring keeps a chunk until its square is past the ring by its margin
/// (`sapphire_world::field::ring::MARGIN`), so every root in it is past the edge.
pub const GRASS_FADE: f32 = 8.0;

/// How far past the grass ring a root may lie and its plant still be listed, in metres (M6 G11c): the vertex stage's
/// distance from the eye, in its own `f32` sums, can fall a few millionths of the ring nearer than the CPU's, and a
/// plant it finds inside stands, so the CPU leaves out only those clearly past it.
const RING_ROOM: f32 = 1.0 / 64.0;

/// A far level of the grass ring's clumps (M6 G11c, [`FieldSettings::grass_levels`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrassLevel {
    /// From how far a plant draws it, in metres from the eye to its root across the ground, give or take half
    /// [`GRASS_LEVEL_BAND`] by the plant's hash.
    pub from: f32,
    /// The share of its mesh's triangles it draws, the first of them: a grass bake's blades lie one after another,
    /// a golden angle apart about the clump, so the first of them stand all round it.
    pub blades: f32,
    /// How much wider across the ground it draws, about its root: its blades, their spread and their lean, so the
    /// blades it draws cover about what all of them did (`blades · grow` is 1), at their own height.
    pub grow: f32,
}

/// The grass ring's far levels, level 1 and 2 (M6 G11c): a half of a clump's blades from 20 m, twice as wide, and a
/// third of them from 40 m, three times as wide.
pub const GRASS_LEVELS: [GrassLevel; 2] = [
    GrassLevel { from: 20.0, blades: 0.5, grow: 2.0 },
    GrassLevel { from: 40.0, blades: 1.0 / 3.0, grow: 3.0 },
];

/// The band about each of [`GRASS_LEVELS`]' distances over which a plant's switch falls by its hash, in metres (M6
/// G11c): no ring where a level begins, only clumps changing one by one as the eye moves.
pub const GRASS_LEVEL_BAND: f32 = 4.0;

const _: () = assert!(size_of::<FieldDrawBlock>() == 80);

/// A run of the plant buffer in a draw: its first plant, how many of the draw's plants come before
/// it, the light list its plants take on the per-object path (M6 G2d; 0 on the clustered path), and
/// the share of their sink its trees take at the last mesh level (M6 W16d, [`FieldLists::sink_ramp`]; an `f32`'s
/// bits), or a ring grass run's ground in the main view (M6 G4d, [`ground_word`]), 0 for every other run, as
/// `foliage.wgsl` reads a `vec4<u32>`. Chunks join a run only with the same last word.
type Run = [u32; 4];

/// A placed chunk.
#[derive(Clone, Copy, Debug)]
struct Chunk {
    /// A spot tile knows this chunk by the placing it first arrived in, independent of
    /// non-casting grass arriving in the same cell.
    placing: u64,
    kind: u32,
    roots: (Vec3, Vec3),
    /// Its first plant in its cell's, and in the field's buffer (its range's, M6 G2e).
    local: u32,
    first: u32,
    count: u32,
    /// The level the main view drew it at last frame, for hysteresis.
    held: Option<u8>,
    /// The level its plants cast at last frame (the main view's, or by distance), where its kind
    /// casts and draws: a change leaves the kept cascades' maps of it stale.
    cast: Option<u8>,
    /// What the cascades' maps hold of it, as each was last drawn (M6 W28c): which kept maps a change of
    /// [`Self::cast`] reaches.
    kept: KeptChunk,
    /// On the per-object light path (M6 G2d): its four most influential lights by its box, chosen at
    /// [`FieldLists::light_turn`] `lit` with the box grown by `lit_reach`.
    lights: ObjectLightList,
    lit: u64,
    lit_reach: f32,
    /// Its crossfade from the level it switched from, while one runs.
    fade: Option<Fade>,
    /// Its cell's far trees of its kind (M6 W16c, [`FieldChunk::far`]).
    far: bool,
    /// Its plants' worst sink byte (M6 W28e, [`worst_sink`]), which grows its listing box down in the main view by
    /// [`deepest_sink`] ([`listing_box`]).
    sink: u8,
    /// A ring grass chunk's ground word (M6 G4d, [`ground_word`]), taken from the terrain at its turn `ground_turn`
    /// ([`FieldFrameInputs::ground`]); 0 until taken.
    ground: u32,
    ground_turn: u32,
    /// The wind volumes that may reach its plants (M6 Y1c, [`FieldLists::follow_air`]): bits 0 to 7 this frame's,
    /// 8 to 15 the last drawn frame's ([`WindPush::held_box`]), which its draws' blocks carry to the vertex stage.
    air: u16,
    /// How much farther than its kind's reach those volumes carry its plants, in metres: 0 where none reaches.
    wind: f32,
}

/// What the cascades' maps hold of a chunk, as each was last drawn (M6 W28c), as the shadow plan's
/// `KeptCaster` holds an instance's: bit `i` of `maps`, cascade `i`'s map listed its plants, cast at
/// `levels[i]`. A listed chunk the cap left out counts as held, which can only leave a map stale that
/// needn't be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct KeptChunk {
    maps: u8,
    levels: [u8; MAX_CASCADES],
}

impl KeptChunk {
    /// The level cascade `index`'s map holds the chunk at, where it holds it.
    fn held(&self, index: usize) -> Option<u8> {
        (self.maps & 1 << index != 0).then_some(self.levels[index])
    }

    /// Cascade `index`'s map, drawn this frame, lists the chunk cast at `level`.
    fn hold(&mut self, index: usize, level: u8) {
        self.maps |= 1 << index;
        self.levels[index] = level;
    }

    /// The cascades not drawn this frame (`drawn`) whose maps a change of the chunk's casting level to `cast`
    /// leaves stale: each whose map holds it at another level or holds it while it casts nothing now, and each
    /// whose fit (`fits`, each cascade's test of a sphere as its map is kept; `None`, which can't tell, holding
    /// it) holds its casting volume `sphere` where its map lacks it at its new level. Any other map would draw the
    /// same casters again.
    fn reached(
        &self,
        cast: Option<u8>,
        sphere: &Sphere,
        fits: &[Option<HoldsSphere<'_>>; MAX_CASCADES],
        drawn: u8,
    ) -> u8 {
        let mut stale = 0;
        for (index, &fit) in fits.iter().enumerate() {
            if drawn & 1 << index != 0 {
                continue;
            }
            let lists = cast.filter(|_| fit.is_none_or(|holds| holds(sphere)));
            if lists != self.held(index) {
                stale |= 1 << index;
            }
        }
        stale
    }
}

/// The cascades replayed this frame (M6 S1g, [`FieldFrameInputs::replay_eyes`]).
fn replayed_mask(eyes: &[Option<Vec3>; MAX_CASCADES]) -> u8 {
    (eyes.iter().enumerate()).filter(|(_, eye)| eye.is_some()).fold(0, |bits, (index, _)| bits | 1 << index)
}

/// A chunk's crossfade: the level it switched from, and the frame time it switched.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fade {
    from: u8,
    since: f64,
}

/// A placed cell: its chunks and their plants, in its own order.
#[derive(Clone, Debug, Default)]
struct Cell {
    chunks: Vec<Chunk>,
    plants: Vec<FieldInstance>,
}

impl Cell {
    /// `chunk`'s plants, in the cell's order.
    fn plants_of(&self, chunk: &Chunk) -> &[FieldInstance] {
        &self.plants[chunk.local as usize..(chunk.local + chunk.count) as usize]
    }
}

/// A submesh a kind draws at a level.
#[derive(Clone, Copy, Debug)]
struct KindSubmesh {
    indices: (u32, u32),
    material: MaterialHandle,
    slot: u32,
    /// Its material's slot in its mesh, which [`FieldKind::palette_of`] reads (M6 G4b).
    mesh_slot: u32,
    coverage: Coverage,
    /// Its mesh's texel density for it ([`crate::coverage::TexelDensity::of_draw`]).
    density: f32,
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
    /// Its impostor (M6 W16): the material its cards draw in, and the frame its atlas's views look at, the
    /// sphere around its mesh's bounds.
    impostor: Option<(KindSubmesh, Sphere)>,
}

/// A chunk a view draws: its kind, level and plants, and its distance from the eye (an `f32`'s
/// bits, which order as the distances do). A kind's chunks at a level draw in `order`, the cells' order
/// and then each cell's (M6 G2e: not by where their ranges lie, so a draw's plants keep their order
/// whatever the buffer's ranges).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Listed {
    level: u8,
    kind: u32,
    /// 0, or a crossfading chunk's crossfade word at this level.
    crossfade: u32,
    order: u32,
    first: u32,
    count: u32,
    near: u32,
    /// Its light list's index in the list buffer, on the per-object path (M6 G2d).
    list: u32,
    /// Its chunk's ground word in the main view (M6 G4d, [`ground_word`]): a ring grass chunk's, where the tier draws
    /// the ring's edge over terrain; 0 for every other.
    ground: u32,
    /// Its chunk's [`Chunk::air`] (M6 Y1c): a draw's block carries its chunks' together.
    air: u16,
    /// A cascade's chunk its fit lists that the receivers in view leave out (M6 S1g): it ranks its group and takes
    /// its share of the cap as the fit's listing has it, and draws nothing. Last, so it never orders two listings
    /// (`order` tells every chunk apart).
    unseen: bool,
}

/// A balanced refit's second half's share of the field's casters (M6 S1f), kept by its first half: drawn in its
/// second as listed, at the first half's frame's levels, plant ranges and air. Refilled each first half, so a
/// refit allocates nothing once its lists have grown.
#[derive(Clone, Debug, Default)]
struct RefitShare {
    /// Whether it holds a first half's share its second half hasn't drawn.
    live: bool,
    /// The refit's serial and its cascade (the shadow plan's [`BalancedHalves`]).
    serial: u64,
    cascade: usize,
    /// Whether its kinds cast their canopy proxies, as the first half listed them.
    proxies: bool,
    /// What the second half draws, and the cells its chunks lie in, in their order: a cell among them placed again or
    /// taken out before it turns the field ([`FieldLists::turn`]), as its ranges may then hold other plants.
    rest: Vec<Listed>,
    cells: Vec<[i32; 2]>,
    /// Every chunk the new fit listed, both halves', by its cell and index there, with its level: what the map holds
    /// once whole. By cell, since cells placed between the halves come between the others in their order.
    all: Vec<(ChunkId, u8)>,
    /// Every chunk's casting level at the first half, by its cell and index: one whose level changed before the
    /// second half leaves the map stale where the new fit lists it otherwise now, as it would a map drawn whole then.
    casts: Vec<(ChunkId, Option<u8>)>,
    /// The first half's draws' reads (M6 G2d), which the whole map holds with the second's.
    reads: Vec<FieldRead>,
}

/// A chunk by its cell and its index there, which order as the cells' chunks do (M6 S1f).
type ChunkId = ([i32; 2], u32);

/// A kind's chunks at a level in a view's list, drawn together: its level, its nearest chunk's
/// distance, and its listed chunks.
type Group = (u8, u32, Range<usize>);

/// What a frame's field needs from the renderer.
pub(crate) struct FieldFrameInputs<'a> {
    pub meshes: &'a MeshPool,
    pub materials: &'a [MaterialRecord],
    /// The spot tiles this frame draws, by tile (M6 G2d).
    pub spots: [Option<SpotFit>; MAX_SPOT_SHADOWS],
    /// The main view's camera, and its scene's size in pixels; `None` draws nothing.
    pub camera: Option<(&'a CameraData, (u32, u32))>,
    /// On the per-object light path, what the chunks' light lists are chosen by (M6 G2d).
    pub lights: Option<RoomLights<'a>>,
    /// A camera cut: levels are chosen afresh.
    pub cut: bool,
    /// The frame's time in seconds, which a crossfade runs by.
    pub time: f64,
    pub settings: FieldSettings,
    /// An editor's preview, none in a game or a capture.
    pub preview: FieldPreview,
    /// How far a plant of a mesh reaches at unit wind (`foliage::wind_reach` of its materials), and how hard the
    /// frame's wind pushes it there: its margin past its bounds, padded by the volumes that reach each chunk alone
    /// (M6 Y1c).
    pub air: &'a dyn Fn(&MeshRecord) -> f32,
    pub push: &'a WindPush,
    /// The cascades this frame draws.
    pub cascades: [Option<CascadeFit>; MAX_CASCADES],
    /// Those of them culled to the receivers in view (M6 S1g, the shadow plan's), each with its test: a chunk its fit
    /// lists that misses it is listed still, ranked and counted under the cap as the fit's listing has it, and drawn
    /// nowhere, so the cascade draws the fit's draws less what the receivers can't see.
    pub regions: CasterRegions<'a>,
    /// Per cascade drawn again only because the receivers left the region its map was culled to (M6 S1g, the shadow
    /// plan's): the eye its map's casters were chosen from, which its chunks are ranked from under the cap.
    pub replay_eyes: [Option<Vec3>; MAX_CASCADES],
    /// The halves of a balanced refit this frame draws (M6 S1f, the shadow plan's): a first half's cascade lists the
    /// field afresh for its new fit, draws half its casters' triangles and keeps the rest for its second half, which
    /// draws them as listed.
    pub refit: BalancedHalves,
    /// Every cascade's fit this frame, drawn or held (M6 W28c, the shadow plan's): which kept maps a chunk's
    /// change of level reaches. `None` where the plan keeps none, which can't tell, so reaches it.
    pub kept: [Option<CascadeFit>; MAX_CASCADES],
    /// Where each cascade's slice of the main view begins, in metres from the eye (M6 line 51): a kind casts its
    /// canopy proxy only into one that begins [`FieldSettings::proxy_distance`] or farther off.
    pub cascade_starts: [f32; MAX_CASCADES],
    /// Foliage's material blocks and the wind, which the field's group 2 binds.
    pub foliage_materials: &'a wgpu::Buffer,
    pub wind: &'a wgpu::Buffer,
    /// The ground the grass ring's edge takes its colour from (M6 G4d): the zone's terrain and its turn, which moves
    /// whenever the renderer is given terrain or tiles again or changes tier, so a ring grass chunk takes its ground
    /// once a turn ([`TerrainFrame::ground_color`]); none where the zone has no terrain, whose grass keeps its own
    /// colour.
    pub ground: Option<(&'a TerrainFrame, u32)>,
    /// The frame draws foliage weathered (M6 G4, [`Pipelines::foliage_weathered`]).
    pub weathered: bool,
    /// The terrain's coarsest grid a metre of distance from the eye (M6 W16d,
    /// [`crate::terrain::TerrainSettings::sink_grid`]), which an impostor tree's sink reads; 0 where the zone has
    /// no terrain, so no card sinks.
    pub sink_grid: f32,
}

/// A ring grass chunk's ground word (M6 G4d), the last of its runs' words (`foliage.wgsl`'s `field_edge`): the
/// ground's linear `color` as its square root (for the darks' precision) in RGB, eight bits each, and 255 in A, which
/// says the run has a ground; 0 says none.
#[must_use]
pub fn ground_word(color: [f32; 3]) -> u32 {
    let byte = |channel: f32| (channel.max(0.0).sqrt().min(1.0) * 255.0).round() as u8;
    u32::from_le_bytes([byte(color[0]), byte(color[1]), byte(color[2]), 255])
}

/// What a frame's trail (M6 W15b) needs from the renderer's packet.
pub(crate) struct TrailFrameInputs<'a> {
    pub settings: GrassTrailSettings,
    /// Presentation time, in seconds.
    pub time: f64,
    /// The main view's eye; `None` draws nothing.
    pub eye: Option<Vec3>,
    /// The frame's characters, whose bodies write the trail.
    pub characters: &'a [CharacterInstance],
    pub terrain: Option<&'a TerrainFrame>,
    pub wind: &'a WindField,
    /// Deep snow's press in the same buffer (M6 V8a).
    pub press: PressInputs,
}

/// The foliage field: its CPU side's lists and its GPU side, and grass's interaction buffer (M6 W15b), which
/// its plants read.
pub(crate) struct FoliageField {
    lists: FieldLists,
    gpu: FieldGpu,
    trail: GrassTrail,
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
    /// Every placed plant, each chunk's in a range of its own, as the plant buffer holds them (M6 G2e).
    plants: PlantBuffer,
    /// Per kind, its plants placed that may cast: a far chunk's (M6 W16c) never do, so a field holding only
    /// far trees of a casting kind keeps the cascades as an empty one does, however the wind moves them.
    placed: Vec<u32>,
    /// The replayed cascades' eyes the last frame handed it (M6 S1g, [`FieldFrameInputs::replay_eyes`]).
    replay_eyes: [Option<Vec3>; MAX_CASCADES],
    /// The cells changed since [`Self::placed`] was counted: a frame counts them, and lays the plants out
    /// if an arrival found no room, once, however many cells were placed or taken out before it
    /// ([`Self::settle`]).
    cells_changed: bool,
    /// Bit `i`: cascade `i`'s kept map no longer holds what the field would cast into it, since a chunk's casting
    /// level changed after it drew (M6 W28c, [`KeptChunk::reached`]; every bit with [`FieldSettings::cast_masks`]
    /// off, or for a texture a casting kind reads), gathered since the shadow plan last asked
    /// ([`FoliageField::casters`]).
    cast_changed: u8,
    /// How many times [`Self::plants`] was laid out whole, and how many of those a frame's stats have counted:
    /// a lay-out happens in whichever of [`FoliageField::casters`] and [`Self::begin`] settles first, so the
    /// frame counts those since the last frame's (M6 G2e: counted from `begin` alone, the shadow plan's settle
    /// came first and the row read 0).
    repacks: u64,
    repacks_counted: u64,
    /// Chunks placed over the field's life, for [`Chunk::placing`].
    placings: u64,
    /// Per kind, as [`FoliageField::casters`] last found it: how far a plant reaches past its root and
    /// whether it moves in the frame's wind, or `None` where it casts no shadow or its mesh is gone.
    cast_reach: Vec<Option<(f32, bool)>>,
    /// What [`Self::follow_air`] last worked the chunks' wind volumes out from (M6 Y1c): per kind its mesh's reach
    /// at [`MAX_SCALE`] and its materials' at unit wind, the frame's push, whether a cell changed since, and
    /// whether any chunk may hold a volume.
    air_reaches: Vec<[f32; 2]>,
    air_push: WindPush,
    air_stale: bool,
    air_held: bool,
    /// Whether a frame's draws past the cap were logged: once a field.
    warned: bool,
    /// Times a texture a casting kind's draws read was raised, lowered or rewritten (M6 G2d): what a
    /// spot tile's signature knows the change by, as the cascades know it by [`Self::cast_changed`].
    texture_turns: u64,
    /// Turned whenever a balanced refit's kept share may no longer draw as listed (M6 S1f, [`FieldCasters::turn`]): a
    /// cell it lists placed again or taken, the plants laid out again, the kinds set, or a texture a casting kind
    /// reads changed. A new cell takes free ranges alone and doesn't turn it, nor one the share doesn't list; a cell
    /// whose casting plants change still forgets the kept maps, as under split, which spoils the refit in flight.
    turn: u64,
    /// A balanced refit's second half's share of the field's casters, as its first half listed them (M6 S1f), and the
    /// one a second half draws from, set aside at its frame's start so a first half then keeps its own in the other.
    refit: RefitShare,
    refit_drawn: RefitShare,
    /// The cascade whose draws this frame are a balanced refit's second half (M6 S1f), drawn through the group that
    /// binds its first half's wind.
    held_cascade: Option<usize>,
    /// This frame's first half kept a share for its second (M6 S1f), whose wind is the frame's.
    kept_share: bool,
    /// A first half's scratch (M6 S1f): per chunk listed for its new fit, whether the trail can move it and its cell
    /// and index there; each listed chunk's triangles; those it draws. A second half's: what the fit lists now.
    pushable: Vec<bool>,
    listed_ids: Vec<ChunkId>,
    triangles: Vec<u64>,
    taken: Vec<Listed>,
    now: Vec<(u32, u8)>,
    /// The draws the texture coverage reads (M6 G2d): the main view's this frame, and each cascade's as
    /// the field last drew it, which a held cascade's map still holds.
    main_reads: Vec<FieldRead>,
    cascade_reads: [Vec<FieldRead>; MAX_CASCADES],
    /// On the per-object light path (M6 G2d): turned when the frame's lights change, or when a frame
    /// lights the field after one that didn't, which chooses every drawn chunk's lights again; whether
    /// the last frame lit it; and this frame's distinct lists, the empty one first, by index.
    light_turn: u64,
    lit_last: bool,
    light_lists: Vec<ObjectLightList>,
    light_index: HashMap<ObjectLightList, u32>,
    /// The kinds as their meshes draw this frame.
    resolved: Vec<KindDraws>,
    /// The frame's grass ring, in metres: its grass kinds' draws fade toward it (M6 W15a).
    grass_ring: f32,
    /// The frame's [`FieldFrameInputs::sink_grid`] (M6 W16d), which its impostor draws' blocks carry.
    sink_grid: f32,
    /// Where the last mesh level's sink ramps in, in metres of a chunk's nearest distance (M6 W16d): from 0 at
    /// the tier's switch to it to all of it at the impostors' return distance, `level_distances`' last over
    /// [`LEVEL_RETURN`] in ([`Self::sink_ramp`]).
    sink_band: [f32; 2],
    /// Whether the frame's last mesh levels ramp into their cards' sink (M6 W16d): where the tier draws
    /// impostors ([`FieldSettings::impostors`]) and no preview forces a level, as the cap's impostors.
    ramps: bool,
    /// The frame's [`FieldSettings::palette`].
    palette: Option<u8>,
    /// Whether the frame's tier draws vines only within a reach (M6 G10): their coarsest level is then near
    /// by construction, so the cap ranks it with the finest.
    vines_near: bool,
    // A frame's lists, kept for their allocations.
    listed: Vec<Listed>,
    /// A chunk's runs of plants the main view lists (M6 G11c, [`ring_spans`], [`grass_spans`]): each its levels past
    /// its chunk's (the grass levels', or 0) and its first plant and count.
    spans: Vec<(u8, [u32; 2])>,
    /// Whether the frame draws the grass ring's far levels (M6 G11c, [`FieldSettings::grass_levels`]).
    grass_levels: bool,
    /// The main view's chunks at a mesh level only their kind's cards reach into the view by (M6 W28e): each joins
    /// its level group's cards where the cap turns the group to them ([`Self::fit_impostors`]), and is culled
    /// otherwise, so it never weighs in the cap's ranking.
    card_only: Vec<Listed>,
    /// How many of [`Self::card_only`] the main view's last listing joined to their cards, which count as drawn.
    cards_joined: u32,
    /// Where the frame's cap draws trees it has no room for as impostors (M6 G2f, [`FieldSettings::cap_impostors`]),
    /// the light list an impostor's run takes (the empty one's index, 0 off the per-object path).
    cap_impostors: Option<u32>,
    /// Whether the last [`Self::list_draws`] left out a crossfading draw (M6 G2c).
    fades_left_out: bool,
    groups: Vec<Group>,
    /// [`Self::fit_impostors`]' scratch (M6 G2f): each level group's draws, its kind where it could join its
    /// impostors and whether it joined them the frame before, the kinds whose impostors draw, and the kinds
    /// joining them.
    fit: Vec<(u32, Option<u32>, bool)>,
    fit_held: Vec<u32>,
    fit_joined: Vec<u32>,
    /// The (kind, level) groups the main view's cap joined to their impostors the frame before (M6 G2f), so a
    /// group past the cut stays past it while it still competes: [`Self::group_listed`] ranks them after every
    /// other level group, and one comes back only with room for it twice, even on a frame that would fit. They
    /// belong to the view and the tier's cap they were made under, so a camera cut, new kinds or a change of
    /// `fit_under` (the cap and level distances they were made under) forgets them (they held an unrelated view's trees
    /// as impostors).
    fit_last: Vec<(u32, u8)>,
    fit_under: (u32, [u32; LEVELS - 1]),
    runs: Vec<Run>,
    /// The frame's run tables (M6 W28e), after its runs in the GPU's buffer: each block's
    /// [`FieldDrawBlock::buckets`] counts from the first of them until the frame's lists are done, then from the first
    /// run.
    tables: Vec<Run>,
    /// The frame's [`FieldSettings::vertex`].
    vertex: FieldVertex,
    blocks: Vec<FieldDrawBlock>,
    draws: Vec<FieldDraw>,
    /// The main view's draws, each cascade's and each spot tile's, in [`Self::draws`].
    main: Range<usize>,
    cascades: [Range<usize>; MAX_CASCADES],
    spots: [Range<usize>; MAX_SPOT_SHADOWS],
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
    /// Its group 2, one for each of the trail's two textures holding the frame's trail (M6 V8c,
    /// [`GrassTrail::current`]).
    group: Option<[wgpu::BindGroup; 2]>,
    /// The renderer's buffers the group binds (foliage's material blocks and the wind) and the trail's generation:
    /// it is made again when one is replaced, as when one of the field's own is.
    bound: Option<(wgpu::Buffer, wgpu::Buffer, u64)>,
    /// The draw blocks' bytes, kept for their allocation.
    staging: Vec<u8>,
    /// The pipelines built, and the generation of the renderer's pipelines they were built from.
    pipelines: Vec<((PositionFormat, FieldPiece), wgpu::RenderPipeline)>,
    generation: u32,
    /// The impostor pipelines (M6 W16), built with the others where a kind has an atlas ([`impostor_pieces`]), and
    /// their layout.
    impostors: Vec<(ImpostorPiece, wgpu::RenderPipeline)>,
    /// The last prepared frame draws foliage weathered (M6 G4): the main view's surfaces are the weathered pieces.
    weathered: bool,
    /// The last prepared frame draws impostors in the scene prepass (M6 W28a, [`FieldSettings::impostor_prepass`]).
    impostor_prepass: bool,
    impostor_layout: wgpu::PipelineLayout,
    /// The trail's refill (M6 W15b) is built on this layout (its group 2 alone), with the others where the
    /// field reads the buffer.
    trail_layout: wgpu::PipelineLayout,
    /// The impostor atlases' group layout, and each kind's group (none for a kind without an atlas), made
    /// again when kinds are set.
    atlas_layout: wgpu::BindGroupLayout,
    atlases: Vec<Option<wgpu::BindGroup>>,
    atlases_stale: bool,
    /// What a balanced refit's second half (M6 S1f) draws the field's share through, made at the first first half.
    held: Option<HeldField>,
}

/// What a balanced refit's second half (M6 S1f) draws the field's share through: the wind as its first half had it,
/// which the renderer copies in on that frame ([`FoliageField::wind_hold`]), the trail's uniforms at rest, which read
/// none (the share holds no chunk the trail can move), and group 2 binding them in the wind's and the trail uniforms'
/// places, made again with the field's.
struct HeldField {
    wind: wgpu::Buffer,
    rest: wgpu::Buffer,
    group: Option<wgpu::BindGroup>,
}

impl HeldField {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let buffer = |label, size| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let wind = buffer("foliage field held wind", size_of::<WindBuffer>() as u64);
        let rest = buffer("foliage field trail at rest", size_of::<grass_trail::TrailUniforms>() as u64);
        queue.write_buffer(&rest, 0, bytemuck::bytes_of(&grass_trail::TrailUniforms::default()));
        Self { wind, rest, group: None }
    }

    fn bytes(&self) -> u64 {
        self.wind.size() + self.rest.size()
    }
}

/// The field's pipelines a warm-up built (M6 G2b), and the generation of the mesh pipelines they were
/// built for.
pub(crate) struct WarmedField {
    generation: u32,
    built: Vec<((PositionFormat, FieldPiece), wgpu::RenderPipeline)>,
    /// The impostor pipelines (M6 W16) it lacked.
    impostors: Vec<(ImpostorPiece, wgpu::RenderPipeline)>,
    /// The trail's refill (M6 W15b), if it was lacking and the field reads the buffer.
    trail: Option<wgpu::RenderPipeline>,
}

/// An edit builds the field from the new mesh set, sharing its foliage module and generation.
pub(crate) type RebuildField = Box<dyn FnOnce(&Pipelines, &Cancel) -> WarmedField + Send>;

impl WarmedField {
    pub(crate) fn count(&self) -> u32 {
        (self.built.len() + self.impostors.len()) as u32 + u32::from(self.trail.is_some())
    }
}

/// The pieces a format's field pipelines are, for `pipelines`' tier: the main pass's, the scene
/// prepass's where it is read and the casters' where shadows are on, each opaque and alpha-tested,
/// the main pass's weathered twins where the frame or a kept weather takes them (M6 G4), and the main pass's
/// `Equal` twins of both where it may test `Equal` against the prepass's depth (M6 W28a).
fn pieces(pipelines: &Pipelines) -> impl Iterator<Item = FieldPiece> + use<> {
    let (prepass, casters) = (pipelines.reads_scene_prepass(), pipelines.casts_shadows());
    let (weathered, equal) = (pipelines.foliage_weathers(), pipelines.equal_depth());
    Coverage::DEPTH_WRITING.into_iter().flat_map(move |coverage| {
        let prepass = prepass.then_some(FieldPiece::Prepass(coverage));
        let caster = casters.then_some(FieldPiece::Caster(coverage));
        let weathered_surface = weathered.then_some(FieldPiece::WeatheredSurface(coverage));
        let twin = equal.then_some(FieldPiece::EqualSurface(coverage));
        let weathered_twin = (equal && weathered).then_some(FieldPiece::EqualWeatheredSurface(coverage));
        [Some(FieldPiece::Surface(coverage)), weathered_surface, twin, weathered_twin, prepass, caster]
            .into_iter()
            .flatten()
    })
}

/// The impostor pipelines for `pipelines`' tier (M6 W16): the main pass's, its weathered twin as [`pieces`]' (M6 G4),
/// and where the main pass may test `Equal` (M6 W28a) their `Equal` twins and the scene prepass's: Mobile-High, which
/// reads the prepass but keeps its own depth, builds no prepass piece and draws its impostors in the main view alone.
fn impostor_pieces(pipelines: &Pipelines) -> impl Iterator<Item = ImpostorPiece> + use<> {
    let (weathered, equal) = (pipelines.foliage_weathers(), pipelines.equal_depth());
    [
        Some(ImpostorPiece::Surface),
        weathered.then_some(ImpostorPiece::WeatheredSurface),
        equal.then_some(ImpostorPiece::EqualSurface),
        (equal && weathered).then_some(ImpostorPiece::EqualWeatheredSurface),
        equal.then_some(ImpostorPiece::Prepass),
    ]
    .into_iter()
    .flatten()
}

/// A cascade's test of a world-space sphere: whether its fit holds it.
type HoldsSphere<'a> = &'a dyn Fn(&Sphere) -> bool;

/// What a frame culls by, once its kinds are resolved: the main view's frustum and camera, and each
/// cascade drawn as a test of a world-space sphere.
struct CullFrame<'a> {
    frustum: Frustum,
    eye: Vec3,
    settings: FieldSettings,
    preview: FieldPreview,
    /// A camera cut: levels are chosen afresh.
    cut: bool,
    /// The frame's time in seconds, which a crossfade runs by.
    time: f64,
    cascades: [Option<HoldsSphere<'a>>; MAX_CASCADES],
    /// [`FieldFrameInputs::regions`] and [`FieldFrameInputs::replay_eyes`] (M6 S1g).
    regions: CasterRegions<'a>,
    replay_eyes: [Option<Vec3>; MAX_CASCADES],
    /// [`FieldFrameInputs::refit`] (M6 S1f), and its first half's new fit as a test.
    refit: BalancedHalves,
    first: Option<HoldsSphere<'a>>,
    /// Where the frame's trail can move a plant rooted there at all ([`GrassTrail::reach`], M6 S1f).
    trail_reach: Option<[f32; 4]>,
    /// Every cascade's fit as its map is kept this frame, drawn or not ([`FieldFrameInputs::kept`], M6 W28c).
    kept: [Option<HoldsSphere<'a>>; MAX_CASCADES],
    /// [`FieldFrameInputs::cascade_starts`] (M6 line 51).
    cascade_starts: [f32; MAX_CASCADES],
    /// The spot tiles drawn this frame, by tile (M6 G2d).
    spots: [Option<SpotFit>; MAX_SPOT_SHADOWS],
    /// On the per-object light path (M6 G2d).
    lights: Option<RoomLights<'a>>,
    /// [`FieldFrameInputs::sink_grid`] (M6 W16d).
    sink_grid: f32,
    /// Where the frame's trail can push a plant (M6 W28e), which grows a chunk's listing box there ([`listing_box`]).
    trail: &'a TrailArea,
    /// [`FieldFrameInputs::ground`] (M6 G4d).
    ground: Option<(&'a TerrainFrame, u32)>,
}

/// Group 2's bindings for the field's pipelines (`foliage.wgsl`): foliage's material blocks (1) and
/// the wind (2), as foliage's scene group binds them, then the draw block (3), the runs (4) and the
/// plants (5), and grass's interaction buffer (M6 W15b, `grass_trail.wgsl`): the trail (6), its
/// uniforms (7) and last frame's copy (8), all the vertex stage's. (Deep snow's press at 9 and 10, which nothing read,
/// went with M6 V8c; M6 G4b's ground at 11 to 13 went with G4d: the ring's edge takes its
/// ground a chunk at a time, in its runs.)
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
    let [trail, trail_uniforms, trail_previous] = grass_trail::group_entries();
    let entries = [
        buffer(1, S::VERTEX_FRAGMENT, storage, false, 0),
        buffer(FOLIAGE_WIND_BINDING, S::VERTEX, uniform, false, size_of::<WindBuffer>()),
        buffer(3, S::VERTEX, uniform, true, size_of::<FieldDrawBlock>()),
        buffer(4, S::VERTEX, storage, false, size_of::<Run>()),
        buffer(5, S::VERTEX, storage, false, size_of::<FieldInstance>()),
        trail,
        trail_uniforms,
        trail_previous,
    ];
    let label = Some("foliage field");
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label, entries: &entries })
}

/// Group 3 of the impostor pipeline (M6 W16, `foliage.wgsl`): the atlas's albedo (0) and surface (1), and its
/// sampler (8): the slots of foliage's material group, whose globals it reads.
pub(crate) fn atlas_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::ShaderStages as S;
    let texture = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: S::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let sampler = wgpu::BindGroupLayoutEntry {
        binding: 8,
        visibility: S::FRAGMENT,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    };
    let label = Some("foliage impostor atlas");
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label,
        entries: &[texture(0), texture(1), sampler],
    })
}

impl FieldLists {
    #[cfg(test)]
    fn place(&mut self, cell: [i32; 2], chunks: &[FieldChunk<'_>]) -> Result<bool, FieldError> {
        self.place_iter(cell, chunks.iter().copied())
    }

    /// Places `chunks` as cell `cell`, replacing what it held; whether the plants of a kind that
    /// casts changed, which leaves the kept cascades' maps stale. Laid out at the next [`Self::settle`].
    fn place_iter<'a>(
        &mut self,
        cell: [i32; 2],
        chunks: impl Iterator<Item = FieldChunk<'a>>,
    ) -> Result<bool, FieldError> {
        let mut placed = Cell::default();
        for (index, chunk) in chunks.enumerate() {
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
            let (held, cast, lights, lit, fade) = (None, None, ObjectLightList::default(), 0, None);
            let (kind, far, kept) = (chunk.kind, chunk.far, KeptChunk::default());
            let sink = worst_sink(chunk.instances);
            self.placings += 1;
            placed.chunks.push(Chunk {
                placing: self.placings,
                kind,
                roots,
                local,
                first: local,
                count,
                held,
                cast,
                kept,
                lights,
                lit,
                lit_reach: 0.0,
                fade,
                far,
                sink,
                ground: 0,
                ground_turn: 0,
                air: 0,
                wind: 0.0,
            });
        }
        let others: usize =
            self.cells.iter().filter(|(at, _)| **at != cell).map(|(_, held)| held.plants.len()).sum();
        let max = u64::from(u32::MAX) / size_of::<FieldInstance>() as u64;
        if (others + placed.plants.len()) as u64 > max {
            return Err(FieldError::TooManyPlants { max });
        }
        let old = self.cells.remove(&cell);
        Self::take_ranges(&mut self.plants, old.as_ref(), &mut placed);
        let kinds = &self.kinds;
        let changed = match &old {
            Some(old) => !Self::cast_plants(kinds, old).eq(Self::cast_plants(kinds, &placed)),
            None => Self::cast_plants(kinds, &placed).next().is_some(),
        };
        // The same casting plants placed again (M6 W28c): the kept maps hold them as they held the old ones, so
        // each casting chunk takes its old one's record, and a level it then casts at is a change from that.
        if let Some(old) = old.as_ref().filter(|_| !changed) {
            let kept = old.chunks.iter().filter(|chunk| Self::casts(kinds, chunk)).map(|chunk| chunk.kept);
            let casting = placed.chunks.iter_mut().filter(|chunk| Self::casts(kinds, chunk));
            casting.zip(kept).for_each(|(chunk, kept)| chunk.kept = kept);
        }
        // A cell placed again may give a balanced refit's kept chunks' ranges to other plants (M6 S1f); a new one
        // takes free ranges alone.
        if old.is_some() {
            self.turn_if_kept(cell);
        }
        self.cells.insert(cell, placed);
        self.cells_changed = true;
        self.air_stale = true;
        Ok(changed)
    }

    /// Whether `kind`'s plants draw at the grass levels this frame (M6 G11c, [`FieldSettings::grass_levels`]): a ring
    /// grass kind's, on a frame that draws them, unless it has impostors, whose levels are the tier's and its cards'.
    /// Such a kind draws at its first mesh level and never crossfades, so its plants list at levels 0 to
    /// [`GRASS_LEVELS`]' length and no further. Its fields apart, so the cull may ask with its chunks borrowed.
    fn grass_levelled_in(on: bool, kinds: &[FieldKind], resolved: &[KindDraws], kind: u32) -> bool {
        let kind = kind as usize;
        on && kinds.get(kind).is_some_and(|kind| kind.ring_grass)
            && resolved.get(kind).is_some_and(|resolved| resolved.impostor.is_none())
    }

    /// Which of the frame's wind volumes may reach each chunk's plants, and how much farther they carry them (M6
    /// Y1c, [`Chunk::air`] and [`Chunk::wind`]): each volume whose sphere meets the box its plants sample the air in,
    /// its roots grown by its kind's mesh at [`MAX_SCALE`] and down by its deepest sink. A volume adds a plant
    /// exactly no air past its sphere, so a chunk none meets is padded, culled, levelled and drawn as with no
    /// volumes at all. Worked out again only when the volumes, the kinds' reach or the cells change; a field with
    /// no volumes about walks no chunk.
    fn follow_air(&mut self, meshes: &MeshPool, air: &dyn Fn(&MeshRecord) -> f32, push: &WindPush) {
        let reach = |mesh: MeshHandle| {
            let record = meshes.records().get(mesh.index()).filter(|_| meshes.is_current(mesh));
            record.map_or([0.0; 2], |record| [cast_reach(record), air(record)])
        };
        self.follow_air_by(reach, push);
    }

    /// [`Self::follow_air`] with a lookup for each kind: its mesh's reach at [`MAX_SCALE`] and its materials'
    /// at unit wind.
    fn follow_air_by(&mut self, reach: impl Fn(MeshHandle) -> [f32; 2], push: &WindPush) {
        let reaches = self.kinds.iter().map(|kind| reach(kind.mesh));
        if !self.air_stale && self.air_push == *push && reaches.clone().eq(self.air_reaches.iter().copied()) {
            return;
        }
        self.air_reaches.clear();
        self.air_reaches.extend(reaches);
        self.air_stale = false;
        self.air_push = *push;
        if !push.has_volumes() && !self.air_held {
            return;
        }
        self.air_held = push.has_volumes();
        for chunk in self.cells.values_mut().flat_map(|cell| cell.chunks.iter_mut()) {
            let [extent, air] = self.air_reaches.get(chunk.kind as usize).copied().unwrap_or_default();
            if air <= 0.0 || !push.has_volumes() {
                (chunk.air, chunk.wind) = (0, 0.0);
                continue;
            }
            let step = f32::from(chunk.sink & 31) / 31.0;
            let sink = 16.0 * step * step;
            let (low, high) = chunk.roots;
            let held =
                push.held_box(low - Vec3::new(extent, extent + sink, extent), high + Vec3::splat(extent));
            chunk.air = held;
            chunk.wind = push.volume_margin(air, held as u8);
        }
    }

    /// What casts into the spot tile `fit` looks through (M6 G2d), by [`Self::cast_reach`] and the trail's furthest
    /// push from it (M6 W28e, [`trail_shift`]): a signature
    /// of its casting chunks there, each its cell, its own placing and the
    /// level it last cast at (all ones for none), and of the casting kinds' texture turns; and whether
    /// any of them moves in the frame's wind.
    fn spot_casters(&self, fit: &SpotFit) -> (u64, bool) {
        let mut signature = Signature::default();
        let (mut any, mut windy) = (false, false);
        for (coord, cell) in &self.cells {
            for chunk in &cell.chunks {
                let reach = self.cast_reach.get(chunk.kind as usize).copied().flatten();
                let Some((reach, moves)) = reach.filter(|_| chunk.count > 0 && !chunk.far) else { continue };
                let reach = reach + chunk.wind;
                // Wherever the trail may push it (M6 W28e), not where this frame's does: every chunk the tile's
                // listing box could take is signed, and the signature stays the same as the trail comes and goes.
                let reach = reach + trail_shift(reach);
                if !fit.holds(&box_sphere(chunk.roots.0 - reach, chunk.roots.1 + reach)) {
                    continue;
                }
                any = true;
                windy |= moves;
                for word in
                    [coord[0] as u32, coord[1] as u32, chunk.placing as u32, (chunk.placing >> 32) as u32]
                {
                    signature.word(word);
                }
                signature.word(chunk.cast.map_or(u32::MAX, u32::from));
            }
        }
        if !any {
            return (0, false);
        }
        signature.word(self.texture_turns as u32);
        signature.word((self.texture_turns >> 32) as u32);
        (signature.0.max(1), windy)
    }

    /// Gives cell `new`'s chunks their ranges of the plant buffer (M6 G2e), and writes their plants: a chunk
    /// whose plants the cell's `old` placing held byte for byte keeps that chunk's range and writes nothing;
    /// the old chunks none kept free theirs; the rest take a range, each run of them next to each other in the
    /// cell's list one range, so they make one run of the buffer. Where a range finds no room, the buffer is
    /// left full and every cell is laid out at the next [`Self::settle`].
    fn take_ranges(plants: &mut PlantBuffer, old: Option<&Cell>, new: &mut Cell) {
        let none = Cell::default();
        let old = old.unwrap_or(&none);
        let mut kept = vec![false; old.chunks.len()];
        let mut placed = vec![false; new.chunks.len()];
        let Cell { chunks, plants: sent } = &mut *new;
        // Match complete chunks first. A new grass chunk with the same plant bytes as
        // a tree must not take the tree's history or displace it from its own range.
        for exact in [true, false] {
            let mut from = 0;
            for (chunk, placed) in chunks.iter_mut().zip(&mut placed) {
                let count = chunk.count;
                if *placed || count == 0 {
                    *placed = true;
                    continue;
                }
                let bytes: &[u8] =
                    bytemuck::cast_slice(&sent[chunk.local as usize..(chunk.local + count) as usize]);
                let same = |at: &usize| {
                    let held = &old.chunks[*at];
                    !kept[*at]
                        && held.count == count
                        && (!exact
                            || (held.kind == chunk.kind
                                && held.roots == chunk.roots
                                && held.far == chunk.far))
                        && bytemuck::cast_slice::<_, u8>(old.plants_of(held)) == bytes
                };
                if let Some(at) = (from..old.chunks.len()).chain(0..from).find(same) {
                    (kept[at], *placed, from) = (true, true, at + 1);
                    if exact {
                        *chunk = Chunk { local: chunk.local, ..old.chunks[at] };
                    } else {
                        chunk.first = old.chunks[at].first;
                    }
                }
            }
        }
        for (chunk, _) in old.chunks.iter().zip(&kept).filter(|(_, kept)| !**kept) {
            plants.free(chunk.first, chunk.count);
        }
        let mut index = 0;
        while index < new.chunks.len() {
            let start = index;
            index +=
                new.chunks[index..].iter().zip(&placed[index..]).take_while(|(_, placed)| !**placed).count();
            if start == index {
                index += 1;
                continue;
            }
            let (local, count) =
                (new.chunks[start].local, new.chunks[start..index].iter().map(|chunk| chunk.count).sum());
            let Some(at) = plants.take(count) else { return };
            for chunk in &mut new.chunks[start..index] {
                chunk.first = at + chunk.local - local;
            }
            plants.write(at, &new.plants[local as usize..(local + count) as usize]);
        }
    }

    /// Takes cell `cell` out: `None` if it held none, else whether it held plants of a kind that casts. Its
    /// chunks' ranges are freed, writing nothing.
    fn remove(&mut self, cell: [i32; 2]) -> Option<bool> {
        let removed = self.cells.remove(&cell)?;
        for chunk in &removed.chunks {
            self.plants.free(chunk.first, chunk.count);
        }
        self.cells_changed = true;
        self.air_stale = true;
        self.turn_if_kept(cell);
        Some(Self::cast_plants(&self.kinds, &removed).next().is_some())
    }

    /// A balanced refit's share its second half hasn't drawn (M6 S1f).
    #[cfg(test)]
    fn share(&self) -> Option<&RefitShare> {
        self.refit.live.then_some(&self.refit)
    }

    /// Turns the field where a balanced refit's kept share lists chunks in cell `cell` (M6 S1f), which is placed again
    /// or taken out: their ranges are freed, for other plants to take before the second half draws them.
    fn turn_if_kept(&mut self, cell: [i32; 2]) {
        if self.refit.live && self.refit.cells.binary_search(&cell).is_ok() {
            self.turn += 1;
        }
    }

    /// A cell's chunks of a kind that casts, with their plants: what its shadows are drawn from. Far trees (M6 W16c)
    /// cast none.
    fn cast_plants<'a>(
        kinds: &'a [FieldKind],
        cell: &'a Cell,
    ) -> impl Iterator<Item = (u32, (Vec3, Vec3), &'a [FieldInstance])> + 'a {
        let casts = |chunk: &&Chunk| Self::casts(kinds, chunk);
        cell.chunks.iter().filter(casts).map(move |chunk| (chunk.kind, chunk.roots, cell.plants_of(chunk)))
    }

    /// Whether `chunk` holds plants of a kind that casts: what its cell's shadows are drawn from.
    fn casts(kinds: &[FieldKind], chunk: &Chunk) -> bool {
        chunk.count > 0 && !chunk.far && kinds[chunk.kind as usize].casts_shadows
    }

    /// If a cell changed since the plants were last counted, counts those that may cast by kind, and lays the
    /// plants out if an arrival's range found no room.
    fn settle(&mut self) {
        if !std::mem::take(&mut self.cells_changed) {
            return;
        }
        if self.plants.full() {
            self.repack();
        }
        self.placed.clear();
        self.placed.resize(self.kinds.len(), 0);
        for chunk in self.cells.values().flat_map(|cell| &cell.chunks).filter(|chunk| !chunk.far) {
            self.placed[chunk.kind as usize] += chunk.count;
        }
    }

    /// Lays every cell's plants out one after another, in the cells' order, as the buffer will hold them
    /// (G2b's layout; since M6 G2e only where a range found no room): the buffer is written whole.
    fn repack(&mut self) {
        self.plants.lay_out(self.cells.values().map(|cell| cell.plants.len() as u32).sum());
        for cell in self.cells.values_mut() {
            let offset = self.plants.append(&cell.plants);
            for chunk in &mut cell.chunks {
                chunk.first = offset + chunk.local;
            }
        }
        self.repacks += 1;
        self.turn += 1;
    }

    /// Starts a frame: no draws, and the counts of what the field holds.
    fn begin(&mut self) {
        self.settle();
        (self.held_cascade, self.kept_share) = (None, false);
        let repacks = std::mem::replace(&mut self.repacks_counted, self.repacks);
        self.draws.clear();
        self.runs.clear();
        self.tables.clear();
        self.blocks.clear();
        self.main = 0..0;
        self.main_reads.clear();
        self.light_lists.clear();
        self.light_index.clear();
        self.cascades = std::array::from_fn(|_| 0..0);
        self.spots = std::array::from_fn(|_| 0..0);
        self.stats = FieldStats {
            kinds: self.kinds.len() as u32,
            cells: self.cells.len() as u32,
            chunks: self.cells.values().map(|cell| cell.chunks.len() as u32).sum(),
            plants: self.cells.values().map(|cell| cell.plants.len() as u32).sum(),
            vines: (self.cells.values().flat_map(|cell| cell.chunks.iter()))
                .filter(|chunk| self.kinds[chunk.kind as usize].vine)
                .map(|chunk| chunk.count)
                .sum(),
            far_trees: (self.cells.values().flat_map(|cell| cell.chunks.iter()))
                .filter(|chunk| chunk.far)
                .map(|chunk| chunk.count)
                .sum(),
            resident_bytes: self.stats.resident_bytes,
            repacks: (self.repacks - repacks) as u32,
            plant_hole_bytes: self.plants.hole_bytes(),
            ..FieldStats::default()
        };
    }

    /// Whether a chunk of a kind that casts, holding plants that may (not a cell's far trees, M6 W16c), has a root in
    /// `area` (M6 S1g: where grass's trail moves a plant, `GrassTrail::stirred`), by the box its roots lie in.
    fn casts_within(&self, area: &TrailArea) -> bool {
        if area.is_empty() {
            return false;
        }
        let mut chunks = self.cells.values().flat_map(|cell| cell.chunks.iter());
        chunks.any(|chunk| {
            let (low, high) = chunk.roots;
            let casts = self.kinds.get(chunk.kind as usize).is_some_and(|kind| kind.casts_shadows);
            casts
                && chunk.count > 0
                && !chunk.far
                && area.meets(Vec2::new(low.x, low.z), Vec2::new(high.x, high.z))
        })
    }

    /// A frame that doesn't draw the field: every chunk forgets its level. The cascades it draws (`drawn`) hold none of
    /// the field's plants, and a chunk that cast leaves stale each other kept map that holds it (M6 W28c), or every
    /// one without `masks` ([`FieldSettings::cast_masks`]); and each of `replayed` (M6 S1g), which stands in for the
    /// map the fits' cull keeps.
    fn forget_levels(&mut self, (drawn, replayed): (u8, u8), masks: bool) {
        for chunk in self.cells.values_mut().flat_map(|cell| cell.chunks.iter_mut()) {
            (chunk.held, chunk.fade) = (None, None);
            if chunk.cast.take().is_some() {
                self.cast_changed |= if masks { chunk.kept.maps & !(drawn & !replayed) } else { u8::MAX };
            }
            chunk.kept.maps &= !drawn;
        }
        self.cascade_reads.iter_mut().for_each(Vec::clear);
        // A change of lights in a frame not culled isn't seen: the next lit frame chooses every chunk's again.
        self.lit_last = false;
    }

    /// The reads of `draws`, as the texture coverage takes them: in a shadow view (`casting`) only the
    /// cut-out ones, since an opaque caster (a canopy proxy among them) casts its triangles whole. An
    /// impostor's draw (M6 W16) reads none of its mesh's textures, only its atlas, which is whole and which
    /// streaming never lowers, so it's left out.
    fn reads(draws: &[FieldDraw], casting: bool, into: &mut Vec<FieldRead>) {
        into.clear();
        let read = draws
            .iter()
            .filter(|draw| draw.impostor.is_none() && (!casting || draw.coverage != Coverage::Opaque));
        into.extend(read.map(|draw| FieldRead {
            material: draw.material.index() as u32,
            density: draw.density,
            near: draw.near,
        }));
    }

    /// Culls the chunks against the main view and each cascade of `frame`, choosing their levels,
    /// and lists the draws, with [`Self::resolved`] set for the frame.
    fn cull(&mut self, frame: &CullFrame<'_>) {
        let (eye, settings, preview) = (frame.eye, frame.settings, frame.preview);
        self.grass_ring = settings.grass_ring as f32;
        self.grass_levels = settings.grass_levels && self.grass_ring > 0.0;
        self.sink_grid = frame.sink_grid;
        let distances = settings.level_distances;
        self.sink_band = [distances[LEVELS - 3] as f32, distances[LEVELS - 2] as f32 * LEVEL_RETURN];
        self.ramps = settings.impostors && preview.level.is_none();
        self.vines_near = settings.vine_reach > 0;
        self.palette = settings.palette;
        self.vertex = settings.vertex;
        self.card_only.clear();
        // A preview's forced level (M6 G2c) shows that level, so its cap leaves out as it always did.
        self.cap_impostors = (settings.impostors && settings.cap_impostors && preview.level.is_none())
            .then(|| frame.lights.map_or(0, |lights| lights.base));
        self.listed.clear();
        // The cascades drawn this frame, whose maps the field lists again below.
        let drawn = (frame.cascades.iter().enumerate())
            .filter(|(_, holds)| holds.is_some())
            .fold(0u8, |bits, (index, _)| bits | 1 << index);
        // Of those, the ones a change of level still leaves stale: a replayed cascade (M6 S1g) stands in for the map
        // the fits' cull keeps, which the change leaves stale, so it is drawn again next frame as that one is.
        let fresh_drawn = drawn & !replayed_mask(&frame.replay_eyes);
        // The chunks' lights on the per-object path (M6 G2d), chosen again when the frame's change.
        if frame.lights.is_some_and(|lights| lights.changed) || frame.lights.is_some() != self.lit_last {
            self.light_turn += 1;
        }
        self.lit_last = frame.lights.is_some();
        if frame.lights.is_some_and(|lights| lights.room > 0) {
            self.light_lists.push(ObjectLightList::default());
        }
        // Each chunk with its plants (a ring grass chunk's sub-runs read them, M6 G11c).
        let chunks = self.cells.values_mut().flat_map(|cell| {
            let Cell { chunks, plants, .. } = cell;
            let plants: &[FieldInstance] = plants;
            chunks.iter_mut().map(move |chunk| {
                let held = chunk.local as usize..(chunk.local + chunk.count) as usize;
                (chunk, &plants[held])
            })
        });
        for (order, (chunk, plants)) in chunks.enumerate() {
            let order = order as u32;
            self.stats.chunks_tested += 1;
            let kind = &self.resolved[chunk.kind as usize];
            let reach = kind.reach + chunk.wind;
            let (min, max) = (chunk.roots.0 - reach, chunk.roots.1 + reach);
            let distance = eye.clamp(min, max).distance(eye);
            // A tier's vine reach (M6 G10): a vine's chunk past it neither draws nor casts.
            let vine = self.kinds[chunk.kind as usize].vine;
            let near_vines = vine && settings.vine_reach > 0;
            let beyond = vine && (!settings.vines || (near_vines && distance > settings.vine_reach as f32));
            // Ring grass past the ring (M6 G11): every plant of it a point (`foliage.wgsl`'s `field_grass_share`).
            let gone = self.grass_ring > 0.0 && self.kinds[chunk.kind as usize].ring_grass && {
                let nearest = eye.clamp(chunk.roots.0, chunk.roots.1) - eye;
                nearest.x * nearest.x + nearest.z * nearest.z >= self.grass_ring * self.grass_ring
            };
            // A cell's far trees (M6 W16c) draw where the tier lets them.
            let far = chunk.far;
            let drawable =
                kind.format.is_some() && chunk.count > 0 && !beyond && !gone && (!far || settings.far_trees);
            let held = if frame.cut { None } else { chunk.held };
            // A kind drawn as impostors (M6 W16) chooses among every level the tier has, its last the
            // impostor's, whatever levels its mesh has.
            let impostor = settings.impostors && kind.impostor.is_some();
            // A ring grass kind under the grass levels (M6 G11c) chooses them by plant, below, at its one mesh level.
            let grass_levels =
                Self::grass_levelled_in(self.grass_levels, &self.kinds, &self.resolved, chunk.kind);
            let levels = if impostor {
                LEVELS
            } else if grass_levels {
                1
            } else {
                kind.levels.len()
            };
            // Far trees always draw as the kind's last: its impostor, else its coarsest level, whatever their
            // distance or a preview's level, so a far chunk the streamer hasn't yet handed over leaves no hole.
            let level = if near_vines || far {
                levels.clamp(1, LEVELS) as u8 - 1
            } else {
                preview.level(&settings, distance, levels, held)
            };
            // What a level draws as: the impostor at the tier's last, where the kind draws them, else its
            // mesh's level, its last where it has fewer.
            let last = kind.levels.len().max(1) as u8 - 1;
            let drawn_as = |level: u8| {
                if impostor && usize::from(level) == LEVELS - 1 { IMPOSTOR_LEVEL } else { level.min(last) }
            };
            let to = drawn_as(level);
            // Its listing box (M6 W28e): the trail's push across, an impostor kind's sink down, and its cards'
            // corners where it draws as them or may fade from them.
            let carded = to == IMPOSTOR_LEVEL
                || held.map(drawn_as) == Some(IMPOSTOR_LEVEL)
                || chunk.fade.is_some_and(|fade| fade.from == IMPOSTOR_LEVEL);
            // Its plants sink in the main view where the frame's ground sinks an impostor kind: as cards by all of
            // their sink at their distance, at a mesh level by its ramp's share at the chunk's nearest (`list_draws`:
            // none nearer than the band, nor without the ramps).
            let deepest = if frame.sink_grid > 0.0 && kind.impostor.is_some() {
                deepest_sink(chunk.sink, chunk.roots, eye, frame.sink_grid)
            } else {
                0.0
            };
            let ramp = if self.ramps { sink_ramp(self.sink_band, distance) } else { 0.0 };
            let main = |cards: bool| (cards, if cards { deepest } else { deepest * ramp });
            // Its far levels grow across the ground (M6 G11c): its box by the most the farthest level its plants may
            // take grows, which its farthest root says.
            let grown = grass_levels.then(|| {
                let (low, high) = chunk.roots;
                let far_x = (eye.x - low.x).abs().max((eye.x - high.x).abs());
                let far = far_x.hypot((eye.z - low.z).abs().max((eye.z - high.z).abs()));
                let reached =
                    GRASS_LEVELS.iter().rev().find(|level| far > level.from - 0.5 * GRASS_LEVEL_BAND);
                KindDraws {
                    reach: kind.reach * reached.map_or(1.0, |level| level.grow),
                    ..KindDraws::default()
                }
            });
            let (low, high) = listing_box(chunk, grown.as_ref().unwrap_or(kind), main(carded), frame.trail);
            if !drawable || frame.frustum.excludes_box(low, high) {
                // A mesh level the cap may turn to its cards, which alone reach into the view: kept aside for it.
                if drawable && impostor && !carded && self.cap_impostors.is_some() {
                    let (low, high) = listing_box(chunk, kind, main(true), frame.trail);
                    if !frame.frustum.excludes_box(low, high) {
                        let (kind, first, count, near) =
                            (chunk.kind, chunk.first, chunk.count, distance.to_bits());
                        let list = 0;
                        self.card_only.push(Listed {
                            level: to,
                            kind,
                            crossfade: 0,
                            order,
                            first,
                            count,
                            near,
                            list,
                            ground: 0,
                            air: chunk.air,
                            unseen: false,
                        });
                    }
                }
                self.stats.chunks_culled += 1;
                // Culled, it holds no level and no fade. So does a chunk kept aside above whose cards then join
                // (`fit_impostors`), and that is right: it drew none of its mesh's levels, only its group's cards,
                // which are the cap's and never a level a chunk holds; so the next frame chooses its level afresh,
                // as for any chunk culled, and its first listed frame starts with no crossfade from its cards, as a
                // group the cap turned to cards returns to its mesh with none (the cap turns no group while a fade
                // runs on the desktops, and the phones don't crossfade).
                (chunk.held, chunk.fade) = (None, None);
            } else {
                chunk.held = Some(level);
                // A switch from a held level that draws otherwise starts a crossfade from what it drew, afresh
                // where one ran: between two of the mesh's levels, or from its last to its impostor and back.
                chunk.fade = match held.map(drawn_as) {
                    // Under the grass levels each plant switches alone, and a fade from a mesh level held from before
                    // they came on would list its plants past the levels' table (M6 G11c).
                    _ if grass_levels => None,
                    _ if far || !settings.crossfade || preview.level.is_some() || preview.still => None,
                    Some(from) if from != to => Some(Fade { from, since: frame.time }),
                    // A fade from an impostor the tier no longer draws has nothing to fade from.
                    Some(_) => chunk.fade.filter(|fade| impostor || fade.from != IMPOSTOR_LEVEL),
                    None => None,
                };
                let step =
                    chunk.fade.and_then(|fade| fade_step((frame.time - fade.since) / CROSSFADE_SECONDS));
                self.stats.chunks_drawn += 1;
                if far {
                    self.stats.far_drawn += chunk.count;
                }

                let fading = chunk.fade.zip(step);
                if fading.is_none() {
                    chunk.fade = None;
                }
                // An impostor (M6 W16) reads no local light: its chunk takes the empty list, choosing none. A
                // mesh level, the outgoing one of a fade to the impostor's included, takes its chunk's.
                // Far trees take none either, at whatever level.
                let meshed = !far
                    && (to != IMPOSTOR_LEVEL || fading.is_some_and(|(fade, _)| fade.from != IMPOSTOR_LEVEL));
                let mesh_list = match frame.lights {
                    Some(lights) if meshed => {
                        if chunk.lit != self.light_turn || chunk.lit_reach != reach {
                            chunk.lights = choose_lights(lights.lights, &box_sphere(min, max));
                            chunk.lit = self.light_turn;
                            chunk.lit_reach = reach;
                            self.stats.lights_chosen += 1;
                        }
                        let (lists, index) = (&mut self.light_lists, &mut self.light_index);
                        match list_index(lists, index, chunk.lights, lights.room) {
                            Some(at) => lights.base + at,
                            None => {
                                self.stats.light_lists_over_room += u32::from(!chunk.lights.is_empty());
                                lights.base
                            }
                        }
                    }
                    Some(lights) => lights.base,
                    None => 0,
                };
                let list = |listed: u8| match frame.lights {
                    Some(lights) if listed == IMPOSTOR_LEVEL => lights.base,
                    _ => mesh_list,
                };
                let (kind, near) = (chunk.kind, distance.to_bits());
                let ring_grass = self.grass_ring > 0.0 && self.kinds[kind as usize].ring_grass;
                // Its farthest root's distance from the eye across the ground, squared.
                let farthest = {
                    let (low, high) = chunk.roots;
                    let far_x = (eye.x - low.x).abs().max((eye.x - high.x).abs());
                    let far_z = (eye.z - low.z).abs().max((eye.z - high.z).abs());
                    far_x * far_x + far_z * far_z
                };
                // What it lists (M6 G11c): all of its plants, or a ring grass chunk reaching past the ring only those
                // rooted inside it, in runs of neighbours in their order, since `field_grass_share` shrinks each plant
                // past it to its root, which draws nothing for its whole vertex stage. Taking one out moves no pixel.
                // Under the grass levels (M6 G11c) each plant at its own level, and in the ring's last band only
                // those its hash keeps.
                let spans = &mut self.spans;
                spans.clear();
                let inside = self.grass_ring + RING_ROOM;
                if grass_levels {
                    let nearest = eye.clamp(chunk.roots.0, chunk.roots.1) - eye;
                    let across = [nearest.x.hypot(nearest.z), farthest.sqrt()];
                    let left_out = grass_spans(plants, eye, self.grass_ring, across, chunk.first, spans);
                    self.stats.ring_plants_left_out += left_out;
                } else if ring_grass && farthest >= inside * inside {
                    self.stats.ring_plants_left_out += ring_spans(plants, eye, inside, chunk.first, spans);
                } else {
                    spans.push((0, [chunk.first, chunk.count]));
                }
                // A ring grass chunk's ground (M6 G4d), taken once a terrain's turn where the tier draws the edge,
                // and only for a chunk reaching the ring's last band: one whose farthest root falls short of it (with
                // a quarter metre's room for rounding) stands whole at every blade, where `field_edge` reads no
                // ground, so its runs keep 0 and still join their neighbours'.
                let banded = self.grass_ring > 0.0 && {
                    let short = (self.grass_ring - GRASS_FADE - 0.25).max(0.0);
                    farthest >= short * short
                };
                let ground = match frame.ground {
                    Some((terrain, turn))
                        if banded && settings.grass_edge && self.kinds[kind as usize].ring_grass =>
                    {
                        if chunk.ground_turn != turn {
                            let (low, high) = chunk.roots;
                            chunk.ground =
                                ground_word(terrain.ground_color([low.x, low.z], [high.x, high.z]));
                            chunk.ground_turn = turn;
                            self.stats.grounds_taken += 1;
                        }
                        chunk.ground
                    }
                    _ => 0,
                };
                // Each level it draws: the one it's at, and while it fades the one it fades from.
                let levels = match fading {
                    Some((Fade { from, .. }, step)) => {
                        self.stats.chunks_fading += 1;
                        let (incoming, outgoing) = fade_words(step);
                        [Some((to, incoming)), Some((from, outgoing))]
                    }
                    None => [Some((to, 0)), None],
                };
                for (level, crossfade) in levels.into_iter().flatten() {
                    let list = list(level);
                    self.listed.extend(self.spans.iter().map(|&(past, [first, count])| Listed {
                        level: level + past,
                        kind,
                        crossfade,
                        order,
                        first,
                        count,
                        near,
                        list,
                        ground,
                        air: chunk.air,
                        unseen: false,
                    }));
                }
            }
            // The level its plants cast at in every cascade: the main view's, or by distance, of its mesh's
            // levels (an impostor's plants cast its coarsest, and so does a tier's near vine, on screen or off).
            let last = kind.levels.len().max(1) as u8 - 1;
            let cast = (drawable && !far && self.kinds[chunk.kind as usize].casts_shadows).then(|| {
                let level = if near_vines {
                    last
                } else {
                    chunk.held.unwrap_or_else(|| preview.level(&settings, distance, kind.levels.len(), None))
                };
                level.min(last)
            });
            // A change leaves stale the kept maps it reaches (M6 W28c), or, without the masks, every one where it
            // cast before, as before them. The cascades drawn this frame list it as it casts now, by its listing
            // box as a caster (M6 W28e).
            if cast != chunk.cast {
                self.cast_changed |= if settings.cast_masks {
                    let casting = box_sphere_of(listing_box(chunk, kind, (false, 0.0), frame.trail));
                    chunk.kept.reached(cast, &casting, &frame.kept, fresh_drawn)
                } else if chunk.cast.is_some() {
                    u8::MAX
                } else {
                    0
                };
            }
            chunk.cast = cast;
            chunk.kept.maps &= !drawn;
        }
        let (start, blocks, runs) = (self.draws.len(), self.blocks.len(), self.runs.len());
        let (tables, run_tables) = (self.tables.len(), self.stats.run_tables);
        let main = ListView::Main { proxies: preview.proxies };
        // The cut's memory (M6 G2f) is the last view's under the last cap: a camera cut or a change of the tier's
        // cap or distances starts afresh, so no unrelated view's groups are held as impostors.
        let under = (settings.max_draws, settings.level_distances);
        if frame.cut || under != self.fit_under {
            self.fit_last.clear();
            self.fit_under = under;
        }
        let mut over = self.list_draws(settings.max_draws, main);
        // The cap never parts a fading chunk's two levels: where it leaves out any fading draw, every fade
        // ends this frame and its chunk draws its new level steady, listed afresh.
        if self.fades_left_out {
            self.draws.truncate(start);
            self.blocks.truncate(blocks);
            self.runs.truncate(runs);
            self.tables.truncate(tables);
            self.stats.run_tables = run_tables;
            self.listed.retain(|listed| listed.crossfade & FADE_OUT == 0);
            self.listed.iter_mut().for_each(|listed| listed.crossfade = 0);
            for chunk in self.cells.values_mut().flat_map(|cell| cell.chunks.iter_mut()) {
                chunk.fade = None;
            }
            self.stats.fades_over_cap = std::mem::take(&mut self.stats.chunks_fading);
            over = self.list_draws(settings.max_draws, main);
        }
        // A chunk only its cards reach into the view by, joined to them, is drawn (M6 W28e), not culled.
        self.stats.chunks_drawn += self.cards_joined;
        self.stats.chunks_culled -= self.cards_joined;
        self.main = start..self.draws.len();
        Self::reads(&self.draws[self.main.clone()], false, &mut self.main_reads);
        self.stats.light_lists = self.light_lists.len() as u32;
        self.stats.draws = self.main.len() as u32;
        self.stats.draws_over_cap = over;

        // Each cascade drawn: the kinds that cast, at the main view's level or by distance. A balanced refit's first
        // half (M6 S1f) lists its new fit and draws its share, its layer still holding the old fit's map; its second
        // half, the share its first kept for it, taken here so a first half this frame keeps its own.
        let halves = frame.refit;
        let share = halves.second.and_then(|(index, serial)| {
            let live = std::mem::replace(&mut self.refit.live, false);
            (live && self.refit.serial == serial && self.refit.cascade == index).then_some(index)
        });
        if share.is_some() {
            std::mem::swap(&mut self.refit, &mut self.refit_drawn);
        }
        let mut share = share;
        let first = halves.first.map(|(index, _, serial)| (index, serial));
        self.held_cascade = None;
        self.kept_share = false;
        for index in 0..MAX_CASCADES {
            let first = first.filter(|&(at, _)| at == index);
            let Some(holds) = frame.cascades[index].or(first.and(frame.first)) else { continue };
            let second = share.take_if(|&mut at| at == index && frame.cascades[index].is_some());
            // A fresh cascade culled to the receivers in view (M6 S1g), and the eye its casters are ranked from: the
            // one its map's were, where it is drawn again only because the receivers left the region it was culled to.
            let region = frame.regions[index].filter(|_| frame.cascades[index].is_some());
            let cast_eye = frame.replay_eyes[index].unwrap_or(eye);
            // Drawn whole, its map holds what it lists now; a first half's layer holds the old fit's map, and a
            // second half's what its first listed.
            let holds_now = first.is_none() && second.is_none();
            self.listed.clear();
            self.pushable.clear();
            self.listed_ids.clear();
            let chunks = self.cells.iter_mut().flat_map(|(&at, cell)| {
                cell.chunks.iter_mut().enumerate().map(move |(index, chunk)| ((at, index as u32), chunk))
            });
            for (order, (id, chunk)) in chunks.enumerate() {
                let kind = &self.resolved[chunk.kind as usize];
                // Far trees (M6 W16c) cast nothing.
                if kind.format.is_none() || chunk.count == 0 || chunk.far {
                    continue;
                }
                let (min, max) =
                    (chunk.roots.0 - (kind.reach + chunk.wind), chunk.roots.1 + (kind.reach + chunk.wind));
                let casting = box_sphere_of(listing_box(chunk, kind, (false, 0.0), frame.trail));
                if !holds(&casting) {
                    continue;
                }
                if !self.kinds[chunk.kind as usize].casts_shadows {
                    self.stats.casters_left_out += 1;
                    continue;
                }
                let Some(level) = chunk.cast else { continue };
                // What the map holds of it now (M6 W28c), the cap's leaving it out or not, and the receivers in
                // view's (M6 S1g): a map is judged by what its fit lists.
                if holds_now {
                    chunk.kept.hold(index, level);
                }
                // A chunk the receivers in view leave out (M6 S1g) is listed still, so the cap ranks and counts as
                // the fit's listing does, and draws nothing.
                let unseen = region.is_some_and(|region| !region.meets(&casting));
                self.stats.caster_chunks += u32::from(!unseen);
                let near = cast_eye.clamp(min, max).distance(cast_eye).to_bits();
                self.listed.push(Listed {
                    level,
                    kind: chunk.kind,
                    crossfade: 0,
                    order: order as u32,
                    first: chunk.first,
                    count: chunk.count,
                    near,
                    list: 0,
                    ground: 0,
                    air: chunk.air,
                    unseen,
                });
                if first.is_some() {
                    let reach = frame.trail_reach;
                    let (low, high) = chunk.roots;
                    let meets = |[x0, z0, x1, z1]: [f32; 4]| {
                        low.x <= x1 && high.x >= x0 && low.z <= z1 && high.z >= z0
                    };
                    self.pushable.push(reach.is_some_and(meets));
                    self.listed_ids.push(id);
                }
            }
            let start = self.draws.len();
            // A canopy proxy only where the cascade's receivers lie far enough off for its hull's facets not to read
            // (M6 line 51): nearer, its shadow's edge is a hard polygon where the leaves' is dappled.
            let far = frame.cascade_starts[index] >= settings.proxy_distance as f32;
            let proxies = settings.proxies && far;
            if let Some((_, serial)) = first {
                self.list_first_half(index, serial, proxies, settings.max_draws);
                self.cascades[index] = start..self.draws.len();
                Self::reads(&self.draws[self.cascades[index].clone()], true, &mut self.refit.reads);
            } else if second.is_some() {
                self.list_second_half(index, settings.max_draws);
            } else {
                let view = ListView::Cascade { proxies };
                self.stats.caster_draws_over_cap += self.list_draws(settings.max_draws, view);
                self.cascades[index] = start..self.draws.len();
                Self::reads(&self.draws[self.cascades[index].clone()], true, &mut self.cascade_reads[index]);
            }
            self.stats.caster_draws += self.cascades[index].len() as u32;
        }

        // Each spot tile drawn (M6 G2d): the kinds that cast, at the level they cast at in the cascades.
        for (tile, fit) in frame.spots.iter().enumerate() {
            let Some(fit) = fit else { continue };
            self.listed.clear();
            for (order, chunk) in self.cells.values().flat_map(|cell| cell.chunks.iter()).enumerate() {
                let kind = &self.resolved[chunk.kind as usize];
                let Some(level) = chunk.cast.filter(|_| kind.format.is_some() && chunk.count > 0) else {
                    continue;
                };
                let (min, max) =
                    (chunk.roots.0 - (kind.reach + chunk.wind), chunk.roots.1 + (kind.reach + chunk.wind));
                if !fit.holds(&box_sphere_of(listing_box(chunk, kind, (false, 0.0), frame.trail))) {
                    continue;
                }
                self.stats.spot_chunks += 1;
                let near = fit.position.clamp(min, max).distance(fit.position).to_bits();
                let (kind, order, first, count) = (chunk.kind, order as u32, chunk.first, chunk.count);
                let ground = 0;
                self.listed.push(Listed {
                    level,
                    kind,
                    crossfade: 0,
                    order,
                    first,
                    count,
                    near,
                    list: 0,
                    ground,
                    air: chunk.air,
                    unseen: false,
                });
            }
            let start = self.draws.len();
            // Cards, never the canopy proxies (M6 line 51): a lamp's receivers are a few metres from its
            // casters, where the proxy's hull reads as a hard polygon, as in a near cascade.
            let view = ListView::Cascade { proxies: false };
            self.stats.spot_draws_over_cap += self.list_draws(settings.max_draws, view);
            self.spots[tile] = start..self.draws.len();
            self.stats.spot_draws += self.spots[tile].len() as u32;
        }
        self.stats.runs = self.runs.len() as u32;
        // The tables follow the runs in the GPU's buffer.
        let first = self.runs.len() as u32;
        for block in self.blocks.iter_mut().filter(|block| block.buckets != NO_TABLE) {
            block.buckets += first;
        }
        let over =
            self.stats.draws_over_cap + self.stats.caster_draws_over_cap + self.stats.spot_draws_over_cap;
        if over > 0 && !std::mem::replace(&mut self.warned, true) {
            tracing::warn!(
                main = self.stats.draws_over_cap,
                cascades = self.stats.caster_draws_over_cap,
                spots = self.stats.spot_draws_over_cap,
                cap = settings.max_draws,
                "the foliage field lists more draws than the tier's cap: the farthest groups are left out \
                 (logged once)"
            );
        }
    }

    /// A balanced refit's first half (M6 S1f), with [`Self::listed`] every chunk cascade `index`'s new fit lists, in
    /// their order, and [`Self::pushable`] which of them the trail can move: draws those the trail can move (their
    /// frame's trail is this one), then the rest in their order till half their triangles are drawn (the chunk
    /// crossing the line with them), each chunk whole, and keeps the others for the second half as listed, with what
    /// the map holds once whole. A listing over the cap draws all of it here, as a whole map would, and keeps none.
    fn list_first_half(&mut self, index: usize, serial: u64, proxies: bool, cap: u32) {
        let view = ListView::Cascade { proxies };
        let mut share = std::mem::take(&mut self.refit);
        share.all.clear();
        share.all.extend(self.listed_ids.iter().zip(&self.listed).map(|(&id, listed)| (id, listed.level)));
        let chunks = self.cells.iter().flat_map(|(&at, cell)| {
            cell.chunks.iter().enumerate().map(move |(index, chunk)| ((at, index as u32), chunk.cast))
        });
        share.casts.clear();
        share.casts.extend(chunks);
        let mut triangles = std::mem::take(&mut self.triangles);
        triangles.clear();
        triangles.extend(self.listed.iter().map(|listed| self.listed_triangles(listed)));
        let whole: u64 = triangles.iter().sum();
        let pushed = triangles.iter().zip(&self.pushable).filter(|(_, pushed)| **pushed);
        let mut drawn: u64 = pushed.map(|(triangles, _)| triangles).sum();
        let mut taken = std::mem::take(&mut self.taken);
        taken.clear();
        share.rest.clear();
        share.cells.clear();
        let listed = self.listed.iter().zip(&triangles).zip(&self.pushable).zip(&self.listed_ids);
        for (((listed, &triangles), &pushed), &(cell, _)) in listed {
            let take = pushed || drawn * 2 < whole;
            if take && !pushed {
                drawn += triangles;
            }
            if take {
                taken.push(*listed);
            } else {
                share.rest.push(*listed);
                if share.cells.last() != Some(&cell) {
                    share.cells.push(cell);
                }
            }
        }
        // Over the cap as a whole, the cap leaves out what a whole map's would: all of it drawn here.
        let marks = (self.draws.len(), self.blocks.len(), self.runs.len(), self.tables.len());
        let (run_tables, proxies_before, cards_before) =
            (self.stats.run_tables, self.stats.proxy_casters, self.stats.card_casters);
        let over = self.list_draws(cap, view);
        if over == 0 && !share.rest.is_empty() {
            let (draws, blocks, runs, tables) = marks;
            self.draws.truncate(draws);
            self.blocks.truncate(blocks);
            self.runs.truncate(runs);
            self.tables.truncate(tables);
            self.stats.run_tables = run_tables;
            (self.stats.proxy_casters, self.stats.card_casters) = (proxies_before, cards_before);
            std::mem::swap(&mut self.listed, &mut taken);
            self.list_draws(cap, view);
        } else {
            share.rest.clear();
            share.cells.clear();
            self.stats.caster_draws_over_cap += over;
        }
        self.kept_share = !share.rest.is_empty();
        (share.live, share.serial, share.cascade, share.proxies) = (true, serial, index, proxies);
        share.reads.clear();
        (self.refit, self.triangles, self.taken) = (share, triangles, taken);
    }

    /// A balanced refit's second half (M6 S1f) in cascade `index`, with [`Self::listed`] what its new fit lists now:
    /// draws the share its first half kept, as listed. Its map then holds what the first half listed, both halves';
    /// where a chunk's casting level changed since and the fit lists it otherwise now, the map is stale, drawn again
    /// on its next turn, as a map drawn whole at the first half would be.
    fn list_second_half(&mut self, index: usize, cap: u32) {
        fn find<K: Ord + Copy, V: Copy>(list: &[(K, V)], key: K) -> Option<V> {
            list.binary_search_by_key(&key, |&(at, _)| at).ok().map(|at| list[at].1)
        }
        let share = std::mem::take(&mut self.refit_drawn);
        let mut now = std::mem::take(&mut self.now);
        now.clear();
        now.extend(self.listed.iter().map(|listed| (listed.order, listed.level)));
        let chunks = self.cells.iter_mut().flat_map(|(&at, cell)| {
            cell.chunks.iter_mut().enumerate().map(move |(index, chunk)| ((at, index as u32), chunk))
        });
        let mut stale = false;
        for (order, (id, chunk)) in chunks.enumerate() {
            let held = find(&share.all, id);
            if let Some(level) = held {
                chunk.kept.hold(index, level);
            }
            let cast = find(&share.casts, id).flatten();
            stale |= chunk.cast != cast && find(&now, order as u32) != held;
        }
        if stale {
            self.cast_changed |= 1 << index;
        }
        self.listed.clear();
        self.listed.extend_from_slice(&share.rest);
        let start = self.draws.len();
        self.stats.caster_draws_over_cap +=
            self.list_draws(cap, ListView::Cascade { proxies: share.proxies });
        self.cascades[index] = start..self.draws.len();
        let reads = &mut self.cascade_reads[index];
        Self::reads(&self.draws[self.cascades[index].clone()], true, reads);
        reads.extend_from_slice(&share.reads);
        self.held_cascade = Some(index);
        self.stats.held_caster_draws = self.cascades[index].len() as u32;
        (self.refit_drawn, self.now) = (share, now);
    }

    /// About the triangles `listed`'s plants draw in a cascade: its level's foliage submeshes' a plant.
    fn listed_triangles(&self, listed: &Listed) -> u64 {
        let kind = &self.resolved[listed.kind as usize];
        let level = kind.levels.get(usize::from(listed.level)).or(kind.levels.last());
        let triangles = level.map_or(0, |submeshes| {
            submeshes.iter().map(|submesh| u64::from(submesh.indices.1 / 3)).sum::<u64>()
        });
        u64::from(listed.count) * triangles.max(1)
    }

    /// The share of its sink a chunk's trees take at a mesh level (M6 W16d), by the chunk's nearest distance
    /// `near`, the distance that chose its level: 0 up to the switch to the last mesh level (so that switch
    /// moves no tree), rising to all of it at the impostors' return distance and past it, where the switch to
    /// and from the card (each tree's sink read at its own distance in both) moves none either.
    fn sink_ramp(&self, near: f32) -> f32 {
        sink_ramp(self.sink_band, near)
    }

    /// Turns [`Self::listed`] into draws, at most `cap` of them: one a kind, level and submesh, over
    /// its chunks' plants merged into runs. Finest levels first (a tier's near vines with them, M6
    /// G10), and within a level the groups nearest the eye first (by their nearest chunk), so the cap
    /// leaves out the coarsest and, of those, the farthest; in the main view with the frame's
    /// [`FieldSettings::cap_impostors`] (M6 G2f), a tree the cap has no room for draws as its impostors instead
    /// ([`Self::fit_impostors`]). With `view`'s proxies on, a kind with a
    /// canopy proxy draws its opaque submeshes and its proxy instead of its cut-out ones; only a
    /// cascade's count as casters. A crossfading chunk's levels group by their fade word, and draw
    /// every submesh alpha-tested. A cascade's chunks the receivers in view leave out (M6 S1g, [`Listed::unseen`])
    /// rank their groups and take the cap's room as listed, and draw nothing: a group of them alone makes no draw.
    /// Returns how many were left out: draws whose plants draw nowhere.
    fn list_draws(&mut self, cap: u32, view: ListView) -> u32 {
        if matches!(view, ListView::Main { .. }) {
            // The main view's counts at draw time are its last listing's: a cap that ends the fades lists the
            // field again, and that listing counts them afresh.
            self.stats.impostors = 0;
            self.stats.impostor_draws = 0;
            self.stats.cap_impostors = 0;
            self.stats.plants_by_level = [0; LEVELS];
            self.stats.vines_drawn = 0;
            self.cards_joined = 0;
        }
        self.fades_left_out = false;
        self.group_listed(false);
        // The mesh levels' share of the cap: all of it, or what the impostor draws leave (M6 G2f).
        let mut meshes = cap;
        if matches!(view, ListView::Main { .. }) && self.cap_impostors.is_none() {
            self.fit_last.clear();
        }
        if let (ListView::Main { proxies }, Some(list)) = (view, self.cap_impostors) {
            match self.fit_impostors(cap, proxies, list) {
                Fit::AsListed => {}
                Fit::EndFades => {
                    self.fades_left_out = true;
                    return 0;
                }
                Fit::Meshes { cap, demoted } => {
                    meshes = cap;
                    if demoted {
                        self.group_listed(true);
                    }
                }
            }
        }
        let (mut made, mut over) = (0u32, 0u32);
        for index in 0..self.groups.len() {
            let (level, near, ref range) = self.groups[index];
            let (at, end) = (range.start, range.end);
            let Listed { kind, crossfade, .. } = self.listed[at];
            let air = self.listed[at..end].iter().fold(0, |air, listed| air | u32::from(listed.air));
            let first_run = self.runs.len() as u32;
            let mut before = 0u32;
            // The main view's mesh levels of a kind whose impostors draw sink toward its cards (M6 W16d).
            let sinks = matches!(view, ListView::Main { .. })
                && level != IMPOSTOR_LEVEL
                && self.ramps
                && self.sink_grid > 0.0
                && self.resolved[kind as usize].impostor.is_some();
            for listed in self.listed[at..end].iter().filter(|listed| !listed.unseen) {
                // A run's last word: an impostor kind's ramp share where it sinks, else its chunk's ground (M6 G4d).
                let ramp =
                    if sinks { self.sink_ramp(f32::from_bits(listed.near)).to_bits() } else { listed.ground };
                // A chunk right after the last run's plants, taking its lights and its ramp, extends it.
                let extends = self.runs.len() as u32 > first_run
                    && self.runs.last().is_some_and(|run| {
                        run[0] + (before - run[1]) == listed.first && run[2] == listed.list && run[3] == ramp
                    });
                if !extends {
                    self.runs.push([listed.first, before, listed.list, ramp]);
                }
                before += listed.count;
            }
            let run_count = self.runs.len() as u32 - first_run;
            // A cascade's group the receivers in view leave wholly out (M6 S1g) takes its share of the cap and draws
            // nothing.
            let unseen = self.listed[at..end].iter().all(|listed| listed.unseen);
            // Its runs' table (M6 W28e), written once a draw of it is made, which its draws share.
            let mut table = None;
            let resolved = &self.resolved[kind as usize];
            if level == IMPOSTOR_LEVEL {
                let Some((submesh, frame)) = resolved.impostor else { continue };
                if made == cap {
                    over += 1;
                    self.fades_left_out |= crossfade != 0;
                    continue;
                }
                made += 1;
                if unseen {
                    continue;
                }
                let buckets = *table.get_or_insert_with(|| {
                    let runs = &self.runs[first_run as usize..];
                    table_of(self.vertex, runs, before, &mut self.tables, &mut self.stats.run_tables)
                });
                self.stats.impostors += before;
                self.stats.impostor_draws += 1;
                let block = self.blocks.len() as u32;
                let share = self.kinds[kind as usize]
                    .impostor
                    .as_ref()
                    .map_or(0.0, |atlas| (atlas.size / IMPOSTOR_VIEWS) as f32 / atlas.size.max(1) as f32);
                self.blocks.push(FieldDrawBlock {
                    position_offset: frame.center.to_array(),
                    material: submesh.slot,
                    position_scale: [frame.radius, share, self.sink_grid],
                    first_run,
                    uv_transform: [0.0; 4],
                    run_count,
                    ring: 0.0,
                    fade: GRASS_FADE,
                    crossfade,
                    palette: self
                        .palette
                        .map_or_else(|| self.kinds[kind as usize].palette_of(submesh.mesh_slot), u32::from),
                    sink_grid: 0.0,
                    buckets,
                    air,
                });
                self.draws.push(FieldDraw {
                    block,
                    format: resolved.format.expect("only drawable kinds are listed"),
                    coverage: Coverage::AlphaTest,
                    material: submesh.material,
                    first_vertex: 0,
                    foliage: 0,
                    indices: 0..6,
                    plants: before,
                    level: (LEVELS - 1) as u8,
                    density: submesh.density,
                    near: f32::from_bits(near),
                    impostor: Some(kind),
                    crossfade,
                });
                continue;
            }
            // A ring grass kind under the grass levels (M6 G11c): every level its one mesh level, the far ones its first
            // blades grown across the ground, and none shrinking toward the ring, which its plants thin toward.
            let ring_grass = self.kinds[kind as usize].ring_grass;
            // The cull lists such a kind at its levels alone (no impostor, no fade), so `level` is one of them.
            let grass_level = Self::grass_levelled_in(self.grass_levels, &self.kinds, &self.resolved, kind)
                .then(|| level.checked_sub(1).and_then(|far| GRASS_LEVELS.get(usize::from(far)).copied()));
            let mesh_level = if grass_level.is_some() { 0 } else { usize::from(level) };
            let submeshes = resolved.levels.get(mesh_level).map_or(&[][..], Vec::as_slice);
            let (ListView::Main { proxies } | ListView::Cascade { proxies }) = view;
            let proxy = resolved.proxy.filter(|_| proxies);
            match (view, proxy) {
                (ListView::Main { .. }, _) => {}
                (ListView::Cascade { .. }, Some(_)) => self.stats.proxy_casters += before,
                (ListView::Cascade { .. }, None) => self.stats.card_casters += before,
            }
            let kept =
                submeshes.iter().filter(|submesh| proxy.is_none() || submesh.coverage == Coverage::Opaque);
            let made_before = made;
            for submesh in kept.chain(proxy.as_ref()) {
                if made == meshes {
                    over += 1;
                    self.fades_left_out |= crossfade != 0;
                    continue;
                }
                made += 1;
                if unseen {
                    continue;
                }
                let buckets = *table.get_or_insert_with(|| {
                    let runs = &self.runs[first_run as usize..];
                    table_of(self.vertex, runs, before, &mut self.tables, &mut self.stats.run_tables)
                });
                let block = self.blocks.len() as u32;
                let (mut position_offset, mut position_scale) =
                    (resolved.dequantize.position_offset, resolved.dequantize.position_scale);
                let mut indices = submesh.indices.0..submesh.indices.0 + submesh.indices.1;
                if let Some(Some(far)) = grass_level {
                    for axis in [0, 2] {
                        position_offset[axis] *= far.grow;
                        position_scale[axis] *= far.grow;
                    }
                    indices.end = indices.start + grass_blades(submesh.indices.1, far.blades);
                }
                self.blocks.push(FieldDrawBlock {
                    position_offset,
                    material: submesh.slot,
                    position_scale,
                    first_run,
                    uv_transform: resolved.dequantize.uv_transform,
                    run_count,
                    ring: if ring_grass && grass_level.is_none() { self.grass_ring } else { 0.0 },
                    fade: GRASS_FADE,
                    crossfade,
                    palette: self
                        .palette
                        .map_or_else(|| self.kinds[kind as usize].palette_of(submesh.mesh_slot), u32::from),
                    sink_grid: if sinks { self.sink_grid } else { 0.0 },
                    buckets,
                    air,
                });
                // A fading level's dither discards, which only the alpha-tested variants do.
                let faded = crossfade != 0 && submesh.coverage == Coverage::Opaque;
                self.draws.push(FieldDraw {
                    block,
                    format: resolved.format.expect("only drawable kinds are listed"),
                    coverage: if faded { Coverage::AlphaTest } else { submesh.coverage },
                    material: submesh.material,
                    first_vertex: resolved.first_vertex,
                    foliage: resolved.foliage,
                    indices,
                    plants: before,
                    level,
                    density: submesh.density,
                    near: f32::from_bits(near),
                    impostor: None,
                    crossfade,
                });
            }
            // Count a mesh group once if the cap kept a draw of it, a fading chunk's at its
            // incoming level alone, so a crossfade (M6 G2c) counts its plants once.
            let incoming = crossfade & FADE_OUT == 0;
            if matches!(view, ListView::Main { .. }) && incoming && made > made_before {
                self.stats.plants_by_level[usize::from(level)] += before;
                if self.kinds[kind as usize].vine {
                    self.stats.vines_drawn += before;
                }
            }
        }
        over
    }

    /// Sorts [`Self::listed`] and groups it into [`Self::groups`] (a kind's chunks at a level and fade word each),
    /// ranked as the cap takes them; `joining` (M6 G2f, a main view over its cap with impostors), within a level the
    /// groups of kinds without an impostor rank first, since one the cap leaves out draws nowhere, where a tree
    /// with one joins its impostors; and the level groups that joined the frame before ([`Self::fit_last`]) rank
    /// after every other level group (before the impostors'), so the cut takes them first.
    fn group_listed(&mut self, joining: bool) {
        self.listed.sort_unstable();
        self.groups.clear();
        let mut at = 0;
        while at < self.listed.len() {
            let Listed { level, kind, crossfade, .. } = self.listed[at];
            let same = |l: &Listed| l.level == level && l.kind == kind && l.crossfade == crossfade;
            let end = at + self.listed[at..].iter().take_while(|l| same(l)).count();
            let near = self.listed[at..end].iter().map(|listed| listed.near).min().unwrap_or(0);
            self.groups.push((level, near, at..end));
            at = end;
        }
        // A tier's near vines (M6 G10) draw at their coarsest level, but only within its reach: the cap ranks
        // them with the finest, so a view at its cap keeps them and leaves out the far coarse groups.
        let (listed, kinds, vines_near) = (&self.listed, &self.kinds, self.vines_near);
        let rank = |level: u8, at: usize| {
            let vine = vines_near && level != IMPOSTOR_LEVEL && kinds[listed[at].kind as usize].vine;
            if vine { 0 } else { level }
        };
        let (resolved, last) = (&self.resolved, &self.fit_last);
        let joins = |level: u8, at: usize| {
            joining && level != IMPOSTOR_LEVEL && resolved[listed[at].kind as usize].impostor.is_some()
        };
        let joined = |level: u8, at: usize| joins(level, at) && last.contains(&(listed[at].kind, level));
        self.groups.sort_unstable_by_key(|(level, near, at)| {
            let impostor = *level == IMPOSTOR_LEVEL;
            (
                impostor,
                joined(*level, at.start),
                rank(*level, at.start),
                joins(*level, at.start),
                *near,
                at.start,
            )
        });
    }

    /// The draws [`Self::groups`]' `index`th makes in the main view, `proxies` as its preview says: an impostor
    /// group's one (none where its kind's impostor can't draw), a level's a submesh each.
    fn group_draws(&self, index: usize, proxies: bool) -> u32 {
        let (level, _, ref range) = self.groups[index];
        let kind = self.listed[range.start].kind;
        let resolved = &self.resolved[kind as usize];
        if level == IMPOSTOR_LEVEL {
            return u32::from(resolved.impostor.is_some());
        }
        let grass = Self::grass_levelled_in(self.grass_levels, &self.kinds, &self.resolved, kind);
        let mesh_level = if grass { 0 } else { usize::from(level) };
        let submeshes = resolved.levels.get(mesh_level).map_or(&[][..], Vec::as_slice);
        let proxy = resolved.proxy.filter(|_| proxies);
        let kept = submeshes.iter().filter(|submesh| proxy.is_none() || submesh.coverage == Coverage::Opaque);
        kept.count() as u32 + u32::from(proxy.is_some())
    }

    /// The main view's cap with its trees' impostors (M6 G2f): where [`Self::groups`] make more than `cap` draws
    /// and a kind there draws impostors, the cap cuts the groups, in its order (within a level, the trees that can
    /// join their impostors after the groups that can't, [`Self::group_listed`]), where every group before the cut
    /// draws whole and, past it, each group of a kind with an impostor joins its impostors (its chunks listed at
    /// the impostor's level, taking `list`, the light list an impostor's run takes) and the rest share what room
    /// is left, coarsest and farthest left out first as before. The cut is the latest that keeps the groups
    /// before it, the impostor draws (a kind's one) and those joining within the cap. So a far tree draws as an
    /// impostor rather than not at all, at the cost of the nearest groups past the cut drawing as impostors too.
    /// The cut holds (no flicker as it moves by a group from frame to frame): the groups that joined the frame
    /// before ([`Self::fit_last`]) rank after the other level groups, and one comes back only with room for it
    /// twice, on a frame that fits as on one over the cap; a frame that fits with nothing joined before is as
    /// listed. A frame with a crossfade (the desktops) over the cap ends its fades first, so no fading level
    /// joins.
    fn fit_impostors(&mut self, cap: u32, proxies: bool, list: u32) -> Fit {
        let draws: u32 = (0..self.groups.len()).map(|index| self.group_draws(index, proxies)).sum();
        if draws <= cap && self.fit_last.is_empty() {
            return Fit::AsListed;
        }
        // The kinds whose impostors draw already, and whether a level group could join its kind's.
        self.fit_held.clear();
        let (mut fading, mut joinable) = (false, false);
        for (level, _, range) in &self.groups {
            let Listed { kind, crossfade, .. } = self.listed[range.start];
            fading |= crossfade != 0;
            let impostor = self.resolved[kind as usize].impostor.is_some();
            if *level != IMPOSTOR_LEVEL {
                joinable |= impostor;
            } else if impostor && !self.fit_held.contains(&kind) {
                self.fit_held.push(kind);
            }
        }
        // Under the cap with nothing joined the frame before, or a fade running (the desktops), as listed; but a
        // frame that fits right after one that joined keeps them joined until they have room to spare.
        if (self.fit_held.is_empty() && !joinable) || (draws <= cap && fading) {
            self.fit_last.clear();
            return Fit::AsListed;
        }
        if fading {
            return Fit::EndFades;
        }
        // Ranked for joining, within a level the trees that can join after the groups that can't: each level
        // group's draws and, where it could join its kind's impostors, its kind.
        self.group_listed(true);
        self.fit.clear();
        for index in 0..self.groups.len() {
            let (level, _, ref range) = self.groups[index];
            let kind = self.listed[range.start].kind;
            if level != IMPOSTOR_LEVEL {
                let impostor = self.resolved[kind as usize].impostor.is_some();
                let last = impostor && self.fit_last.contains(&(kind, level));
                self.fit.push((self.group_draws(index, proxies), impostor.then_some(kind), last));
            }
        }
        // The level groups rank before every impostor group, so `fit` is `groups`' head. From the latest cut back,
        // until the groups before it and the impostor draws fit.
        let (mut cut, mut meshes) = (self.fit.len(), self.fit.iter().map(|&(draws, ..)| draws).sum::<u32>());
        self.fit_joined.clear();
        while cut > 0 && meshes + (self.fit_held.len() + self.fit_joined.len()) as u32 > cap {
            cut -= 1;
            let (group, kind, _) = self.fit[cut];
            meshes -= group;
            if let Some(kind) =
                kind.filter(|kind| !self.fit_held.contains(kind) && !self.fit_joined.contains(kind))
            {
                self.fit_joined.push(kind);
            }
        }
        // A group that joined the frame before (ranked last) comes back only with room for it twice, so a cut
        // that moves by a group's draws from frame to frame doesn't flip it.
        while let Some(&(group, Some(kind), true)) = cut.checked_sub(1).and_then(|at| self.fit.get(at)) {
            let hold = (self.fit_held.len() + self.fit_joined.len()) as u32;
            let joins = !self.fit_held.contains(&kind) && !self.fit_joined.contains(&kind);
            if meshes + hold + group <= cap || meshes - group + hold + u32::from(joins) > cap {
                break;
            }
            cut -= 1;
            meshes -= group;
            if joins {
                self.fit_joined.push(kind);
            }
        }
        let mut demoted = false;
        self.fit_last.clear();
        for index in cut..self.fit.len() {
            if self.fit[index].1.is_none() {
                continue;
            }
            demoted = true;
            let range = self.groups[index].2.clone();
            let Listed { kind, level, .. } = self.listed[range.start];
            self.fit_last.push((kind, level));
            for listed in &mut self.listed[range] {
                (listed.level, listed.list) = (IMPOSTOR_LEVEL, list);
                self.stats.cap_impostors += listed.count;
            }
        }
        // The chunks only their cards reach into the view by (M6 W28e) join their group's: its kind's cards, one
        // draw the cap counted already.
        for aside in self.card_only.iter().filter(|aside| self.fit_last.contains(&(aside.kind, aside.level)))
        {
            self.listed.push(Listed { level: IMPOSTOR_LEVEL, list, ..*aside });
            self.stats.cap_impostors += aside.count;
            self.cards_joined += 1;
        }
        let hold = (self.fit_held.len() + self.fit_joined.len()) as u32;
        Fit::Meshes { cap: cap.saturating_sub(hold), demoted }
    }
}

/// What [`FieldLists::fit_impostors`] made of a main view's groups (M6 G2f).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    /// Draw them as listed, under the whole cap: they fit, or no kind among them draws impostors.
    AsListed,
    /// End the frame's fades and list again.
    EndFades,
    /// The mesh levels draw within `cap`, and the rest is the impostors'; `demoted`, some groups joined their
    /// impostors, so the listing is grouped again.
    Meshes { cap: u32, demoted: bool },
}

impl FieldGpu {
    /// Lets the atlases' groups go, made again at the next frame that draws: a group holds its textures, and a zone
    /// without foliage may never draw one.
    fn forget_atlases(&mut self) {
        self.atlases.clear();
        self.atlases_stale = true;
    }
}

impl FoliageField {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, layouts: &Layouts) -> Self {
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
        let atlas_layout = layouts.field_atlas.clone();
        let impostor_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("foliage impostor"),
            bind_group_layouts: &[
                Some(layouts.frame(FrameGroup::World)),
                Some(&layouts.view),
                Some(&group_layout),
                Some(&atlas_layout),
            ],
            immediate_size: 0,
        });
        // The refill's group 2 alone: groups 0 and 1 are left out, and its pass draws nothing else.
        let refill_layout = grass_trail::refill_layout(device);
        let trail_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grass trail"),
            bind_group_layouts: &[None, None, Some(&refill_layout)],
            immediate_size: 0,
        });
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
                held: None,
                bound: None,
                staging: Vec::new(),
                pipelines: Vec::new(),
                generation: 0,
                impostors: Vec::new(),
                weathered: false,
                impostor_prepass: true,
                impostor_layout,
                trail_layout,
                atlas_layout,
                atlases: Vec::new(),
                atlases_stale: false,
            },
            trail: GrassTrail::new(device, queue, &refill_layout),
        }
    }

    pub(crate) fn draws_mesh(mesh: MeshHandle, meshes: &MeshPool, materials: &[MaterialRecord]) -> bool {
        if !meshes.is_current(mesh) {
            return false;
        }
        let mut resolved = KindDraws::default();
        resolve(&meshes.records()[mesh.index()], materials, &mut resolved);
        resolved.format.is_some()
    }

    /// Sets the kinds a zone's cells name, checked against `meshes`, and takes out every cell; grass's interaction
    /// buffer starts over with the zone.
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
            if !Self::draws_mesh(kind.mesh, meshes, materials) {
                return Err(FieldError::NotFoliage { kind: index });
            }
        }
        self.lists.kinds = kinds.to_vec();
        self.lists.cells.clear();
        // New kinds: the cut's memory names the old ones' indices (M6 G2f).
        self.lists.fit_last.clear();
        self.trail.reset();
        self.lists.repack();
        self.lists.cells_changed = true;
        self.lists.air_stale = true;
        self.gpu.forget_atlases();
        Ok(())
    }

    /// Puts `atlases` in the kinds' atlases' places, kind by kind (M6 W16b): the same kinds' atlases from another
    /// top, or their textures again. The plants and the pipelines stay; the atlases' groups are made again at the
    /// next frame. Refused unless each kind with an atlas gets one and each without gets none.
    pub(crate) fn set_atlases(&mut self, atlases: &[Option<FieldImpostor>]) -> Result<(), FieldError> {
        let kinds = &mut self.lists.kinds;
        let (given, count) = (atlases.len(), kinds.len());
        let other =
            kinds.iter().zip(atlases).position(|(kind, atlas)| kind.impostor.is_some() != atlas.is_some());
        if given != count || other.is_some() {
            return Err(FieldError::OtherAtlases {
                given,
                kinds: count,
                kind: other.unwrap_or(given.min(count)),
            });
        }
        for (kind, atlas) in kinds.iter_mut().zip(atlases) {
            kind.impostor.clone_from(atlas);
        }
        self.gpu.forget_atlases();
        Ok(())
    }

    /// Places `chunks` as cell `cell`, replacing what it held; whether the plants of a kind that
    /// casts changed. The plants are laid out again once, at the next frame.
    pub(crate) fn place<'a>(
        &mut self,
        cell: [i32; 2],
        chunks: impl Iterator<Item = FieldChunk<'a>>,
    ) -> Result<bool, FieldError> {
        self.lists.place_iter(cell, chunks)
    }

    /// Takes cell `cell` out: `None` if it held none, else whether it held plants of a kind that casts.
    pub(crate) fn remove(&mut self, cell: [i32; 2]) -> Option<bool> {
        self.lists.remove(cell)
    }

    /// Notes that a texture material `material` (its index) binds was raised, lowered or rewritten (M6
    /// G2d): where a casting kind's cut-out submeshes draw with it, as the last frame resolved them, its
    /// plants cast through other levels now, and the cascades and spot tiles holding them are drawn again.
    pub(crate) fn texture_changed(&mut self, material: u32) {
        let lists = &mut self.lists;
        let casts = lists.kinds.iter().zip(&lists.resolved).filter(|(kind, _)| kind.casts_shadows);
        let reads = casts.flat_map(|(_, resolved)| resolved.levels.iter().flatten().chain(&resolved.proxy));
        // An opaque submesh casts its triangles whole, reading no texture.
        let cut_out = |submesh: &&KindSubmesh| submesh.coverage != Coverage::Opaque;
        if reads.filter(cut_out).any(|submesh| submesh.material.index() as u32 == material) {
            lists.cast_changed = u8::MAX;
            lists.texture_turns += 1;
            lists.turn += 1;
        }
    }

    /// The most light lists the field's chunks can take on the per-object path (M6 G2d): one a chunk, and
    /// the empty one.
    pub(crate) fn light_room(&self) -> u32 {
        let chunks = self.lists.cells.values().map(|cell| cell.chunks.len() as u32).sum::<u32>();
        if chunks == 0 { 0 } else { chunks + 1 }
    }

    /// This frame's distinct light lists on the per-object path (M6 G2d), the empty one first, for the
    /// list buffer at the base [`FieldFrameInputs::lights`] gave; none on the clustered path.
    pub(crate) fn light_lists(&self) -> &[ObjectLightList] {
        &self.lists.light_lists
    }

    /// The draws the texture coverage reads ([`FieldReads`]).
    pub(crate) fn reads(&self) -> FieldReads<'_> {
        let lists = &self.lists;
        FieldReads {
            main: &lists.main_reads,
            cascades: std::array::from_fn(|index| &lists.cascade_reads[index][..]),
        }
    }

    /// Whether the field has kinds whose pipelines a frame may need.
    pub(crate) fn has_kinds(&self) -> bool {
        !self.lists.kinds.is_empty()
    }

    /// Whether a kind set has an impostor atlas (M6 W16), so the impostor pipeline is built.
    pub(crate) fn has_impostors(&self) -> bool {
        self.lists.kinds.iter().any(|kind| kind.impostor.is_some())
    }

    /// What the field casts into the cascades and the spot tiles this frame, before the shadow plan
    /// keeps their maps by it (`enabled`, the tier's setting; `air` and `push`, how far a mesh's plants reach at unit
    /// wind and how hard the frame's wind pushes them, [`FieldFrameInputs::air`]; `spots`, the frame's chosen
    /// spots' tiles and fits): whether it has
    /// plants placed of a kind that casts, whether any of them moves in the wind, the cascades stale
    /// for the level changes the last frame found, and what casts into each spot tile (M6 G2d). A
    /// tile signs its chunks by the levels the last frame chose, so a chunk that changes level redraws
    /// it the frame after, as a cascade is. And whether any of them is rooted where grass's trail moves
    /// a plant (M6 S1g, [`GrassTrail::stirred`]), read after the trail's frame is prepared.
    pub(crate) fn casters(
        &mut self,
        enabled: bool,
        meshes: &MeshPool,
        (air, push): (&dyn Fn(&MeshRecord) -> f32, &WindPush),
        spots: impl Iterator<Item = (u8, SpotFit)>,
    ) -> FieldCasters {
        let lists = &mut self.lists;
        lists.settle();
        let changed = std::mem::take(&mut lists.cast_changed);
        let mut casters = FieldCasters { changed, turn: lists.turn, ..FieldCasters::NONE };
        if !enabled || self.gpu.pipelines.is_empty() {
            return casters;
        }
        lists.follow_air(meshes, air, push);
        lists.cast_reach.clear();
        for (kind, &plants) in lists.kinds.iter().zip(&lists.placed) {
            let record = meshes.records().get(kind.mesh.index()).filter(|_| meshes.is_current(kind.mesh));
            let reach = record.filter(|_| kind.casts_shadows).map(|record| {
                // Padded everywhere by the global wind and turbulence; the volumes pad only the chunks they reach
                // (`Chunk::wind`), and any plant in the frame that a volume pushes counts as moving (M6 Y1c).
                let air = air(record);
                let margin = push.margin(air, 0);
                (cast_reach(record) + margin, margin > 0.0 || (air > 0.0 && push.has_volumes()))
            });
            lists.cast_reach.push(reach);
            if !kind.casts_shadows || plants == 0 {
                continue;
            }
            casters.placed = true;
            casters.windy |= reach.is_some_and(|(_, windy)| windy);
        }
        // Grass's trail moves a plant from its root (M6 S1g): a casting chunk rooted where it moves one, this frame or
        // as the last frame that ran left it, is drawn again in the fresh cascades, as in the wind.
        casters.trailed = casters.placed && lists.casts_within(self.trail.stirred());
        for (tile, fit) in spots {
            let Some(tile) = Some(usize::from(tile)).filter(|&tile| tile < MAX_SPOT_SHADOWS) else {
                continue;
            };
            let (signature, windy) = lists.spot_casters(&fit);
            casters.spots[tile] = signature;
            casters.spots_windy |= u8::from(windy) << tile;
        }
        casters
    }

    /// The position formats the kinds' meshes draw in, each once in encounter order.
    /// Use the caller's stack storage so an unchanged frame never allocates here.
    fn kind_formats<'a>(
        &self,
        meshes: &MeshPool,
        formats: &'a mut [PositionFormat; PositionFormat::ALL.len()],
    ) -> &'a [PositionFormat] {
        let mut count = 0;
        for kind in &self.lists.kinds {
            let format = meshes.records().get(kind.mesh.index()).and_then(|record| match record.streams {
                MeshStreams::Slab { format, .. } => Some(format),
                MeshStreams::Deformable(_) => None,
            });
            if let Some(format) = format.filter(|format| !formats[..count].contains(format)) {
                formats[count] = format;
                count += 1;
                if count == formats.len() {
                    break;
                }
            }
        }
        &formats[..count]
    }

    /// The position formats it holds pipelines for, built for `pipelines`' generation (a load's warm-up's, before
    /// its kinds are set), and its kinds' (M6 G4): what a later inventory's weathers warm for it.
    pub(crate) fn held_formats(&self, pipelines: &Pipelines, meshes: &MeshPool) -> Vec<PositionFormat> {
        let mut storage = PositionFormat::ALL;
        let mut formats = self.kind_formats(meshes, &mut storage).to_vec();
        if pipelines.field_generation() == self.gpu.generation {
            for ((format, _), _) in &self.gpu.pipelines {
                if !formats.contains(format) {
                    formats.push(*format);
                }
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
        let mut storage = PositionFormat::ALL;
        let formats = self.kind_formats(meshes, &mut storage);
        let built = self.build_formats(device, pipelines, formats);
        built + if self.has_impostors() { self.build_impostor(device, pipelines) } else { 0 }
    }

    /// Builds the impostor pipelines (M6 W16) `pipelines` want that aren't built for their generation
    /// ([`impostor_pieces`]); how many it built.
    pub(crate) fn build_impostor(&mut self, device: &wgpu::Device, pipelines: &Pipelines) -> u32 {
        if pipelines.field_generation() != self.gpu.generation {
            self.forget_pipelines(pipelines.field_generation());
        }
        let mut built = 0;
        for piece in impostor_pieces(pipelines) {
            if self.impostor(piece).is_none() {
                let pipeline = pipelines.build_impostor(device, &self.gpu.impostor_layout, piece);
                self.gpu.impostors.push((piece, pipeline));
                built += 1;
            }
        }
        built
    }

    /// Whether its impostor pipeline is built.
    pub(crate) fn impostor_built(&self) -> bool {
        self.impostor(ImpostorPiece::Surface).is_some()
    }

    fn impostor(&self, piece: ImpostorPiece) -> Option<&wgpu::RenderPipeline> {
        self.gpu.impostors.iter().find(|(built, _)| *built == piece).map(|(_, pipeline)| pipeline)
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
            self.forget_pipelines(pipelines.field_generation());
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
        // The trail's refill (M6 W15b), where the field reads the buffer.
        if !formats.is_empty() && pipelines.trail() == TrailRead::Buffer && !self.trail.has_pipeline() {
            self.trail.set_pipeline(Some(pipelines.build_trail_refill(device, &self.gpu.trail_layout)));
            built += 1;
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

    /// A warm-up's step for the field's pipelines in `formats` it lacks (M6 G2b), and its impostor pipeline
    /// (M6 W16), off the frame's thread: built from `pipelines` with `warm`'s ambient constants and trail's read (M6
    /// W15b, whose refill it builds too where the field reads the buffer), casting the storm deck's shadow where it
    /// says (M6 V12), the constants the mesh pipelines will have once the warm-up's own
    /// step is taken in, if they change, and with the weathered twins of the weathers it keeps (M6 G4). `None` if it
    /// has them all.
    pub(crate) fn warm(
        &self,
        device: &wgpu::Device,
        pipelines: &Pipelines,
        warm: FieldWarm<'_>,
        formats: &[PositionFormat],
    ) -> Option<Step<WarmedField>> {
        let builder = pipelines.for_field(warm);
        let held =
            if builder.field_generation() == self.gpu.generation { &self.gpu.pipelines[..] } else { &[] };
        let missing: Vec<(PositionFormat, FieldPiece)> = formats
            .iter()
            .flat_map(|&format| pieces(&builder).map(move |piece| (format, piece)))
            .filter(|key| !held.iter().any(|(built, _)| built == key))
            .collect();
        let fresh = builder.field_generation() != self.gpu.generation;
        let impostors: Vec<ImpostorPiece> = impostor_pieces(&builder)
            .filter(|&piece| warm.impostors && (fresh || self.impostor(piece).is_none()))
            .collect();
        let trail = builder.trail() == TrailRead::Buffer
            && !formats.is_empty()
            && (fresh || !self.trail.has_pipeline());
        if missing.is_empty() && impostors.is_empty() && !trail {
            return None;
        }
        let step = self.field_step(device, missing, impostors, trail);
        Some(Box::new(move |_, cancel| step(&builder, cancel)))
    }

    /// The exact set already held, including prewarmed formats, weathered twins and depth variants.
    pub(crate) fn rebuild(&self, device: &wgpu::Device) -> Option<RebuildField> {
        (self.pipelines_built() > 0).then(|| {
            self.field_step(
                device,
                self.gpu.pipelines.iter().map(|(key, _)| *key).collect(),
                self.gpu.impostors.iter().map(|(piece, _)| *piece).collect(),
                self.trail.has_pipeline(),
            )
        })
    }

    fn field_step(
        &self,
        device: &wgpu::Device,
        missing: Vec<(PositionFormat, FieldPiece)>,
        impostors: Vec<ImpostorPiece>,
        trail: bool,
    ) -> RebuildField {
        let (device, layouts) = (device.clone(), self.gpu.layouts.clone());
        let impostor_layout = (!impostors.is_empty()).then(|| self.gpu.impostor_layout.clone());
        let trail_layout = trail.then(|| self.gpu.trail_layout.clone());
        Box::new(move |builder, cancel| {
            let mut built = Vec::with_capacity(missing.len());
            for (format, piece) in missing {
                if cancel.is_set() {
                    break;
                }
                built.push(((format, piece), builder.build_field(&device, &layouts, format, piece)));
            }
            let mut built_impostors = Vec::with_capacity(impostors.len());
            if let Some(layout) = &impostor_layout {
                for piece in impostors {
                    if cancel.is_set() {
                        break;
                    }
                    built_impostors.push((piece, builder.build_impostor(&device, layout, piece)));
                }
            }
            let trail = trail_layout
                .filter(|_| !cancel.is_set())
                .map(|layout| builder.build_trail_refill(&device, &layout));
            WarmedField { generation: builder.field_generation(), built, impostors: built_impostors, trail }
        })
    }

    /// Takes in what [`Self::warm`] built, if it was built for the pipelines' generation now; else it was
    /// built for constants or sources since replaced, and what it lacks is built on first use.
    pub(crate) fn adopt(&mut self, warmed: WarmedField, pipelines: &Pipelines) {
        if warmed.generation != pipelines.field_generation() {
            return;
        }
        if self.gpu.generation != warmed.generation {
            self.forget_pipelines(warmed.generation);
        }
        for (key, pipeline) in warmed.built {
            if self.pipeline(key.0, key.1).is_none() {
                self.gpu.pipelines.push((key, pipeline));
            }
        }
        for (piece, pipeline) in warmed.impostors {
            if self.impostor(piece).is_none() {
                self.gpu.impostors.push((piece, pipeline));
            }
        }
        if !self.trail.has_pipeline() {
            self.trail.set_pipeline(warmed.trail);
        }
    }

    /// Drops every pipeline, built for a generation since replaced, for `generation`'s to be built.
    fn forget_pipelines(&mut self, generation: u32) {
        self.gpu.pipelines.clear();
        self.gpu.impostors.clear();
        self.trail.set_pipeline(None);
        self.gpu.generation = generation;
    }

    /// Takes `next`'s pipelines, built for the tier a tier change swaps in (M6 G2b), with the generation
    /// of the pipelines they were built from: the plants and buffers stay its own.
    pub(crate) fn take_pipelines(&mut self, next: &mut Self) {
        std::mem::swap(&mut self.gpu.pipelines, &mut next.gpu.pipelines);
        std::mem::swap(&mut self.gpu.impostors, &mut next.gpu.impostors);
        let (ours, theirs) = (self.trail.take_pipeline(), next.trail.take_pipeline());
        self.trail.set_pipeline(theirs);
        next.trail.set_pipeline(ours);
        // Deep snow's press (M6 V8a): its refill too, whose textures stay its own as the trail's do.
        let (ours, theirs) = (self.trail.press_mut().take_pipeline(), next.trail.press_mut().take_pipeline());
        self.trail.press_mut().set_pipeline(theirs);
        next.trail.press_mut().set_pipeline(ours);
        std::mem::swap(&mut self.gpu.generation, &mut next.gpu.generation);
        self.unbind();
    }

    fn unbind(&mut self) {
        self.gpu.group = None;
        self.gpu.bound = None;
        if let Some(held) = &mut self.gpu.held {
            held.group = None;
        }
    }

    fn pipeline(&self, format: PositionFormat, piece: FieldPiece) -> Option<&wgpu::RenderPipeline> {
        self.gpu.pipelines.iter().find(|(key, _)| *key == (format, piece)).map(|(_, pipeline)| pipeline)
    }

    /// The pipelines built: the field's own and grass's trail refill. Not deep snow's press (M6 V8a), though its
    /// refill lives in grass's interaction buffer: it serves the cover, not the field, and a covering load builds it
    /// with no field, so it is counted apart, in [`SnowPressStats::pipelines`](crate::SnowPressStats).
    pub(crate) fn pipelines_built(&self) -> u32 {
        (self.gpu.pipelines.len() + self.gpu.impostors.len()) as u32 + u32::from(self.trail.has_pipeline())
    }

    /// Its pipelines built with the weather's constant (M6 G4): the main pass's weathered twins and the
    /// impostors', and their `Equal` twins (M6 W28a).
    pub(crate) fn weathered_pipelines(&self) -> u32 {
        let surfaces = self.gpu.pipelines.iter().filter(|((_, piece), _)| piece.weathered()).count();
        let impostors = self.gpu.impostors.iter().filter(|(piece, _)| piece.weathered()).count();
        (surfaces + impostors) as u32
    }

    /// Whether its kinds hold grass a ring places (M6 W15a), which reads grass's interaction buffer (W15b).
    pub(crate) fn has_grass(&self) -> bool {
        self.lists.kinds.iter().any(|kind| kind.ring_grass)
    }

    /// The trail's frame (M6 W15b): its writes from the packet, for what foliage's pipelines `read`.
    pub(crate) fn prepare_trail(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &TrailFrameInputs<'_>,
        read: TrailRead,
    ) {
        let settings = &inputs.settings;
        let bodies = || inputs.characters.iter().map(|character| &character.body);
        self.trail.prepare(
            device,
            queue,
            settings,
            read,
            inputs.time,
            inputs.eye,
            bodies(),
            inputs.wind,
            inputs.terrain,
        );
        self.trail.prepare_press(device, queue, &inputs.press, inputs.eye, bodies(), inputs.terrain);
        // Release the previous textures even if the field draws nothing and skips its next upload.
        if let Some((_, _, generation)) = &self.gpu.bound
            && *generation != self.trail.bindings().generation
        {
            self.unbind();
        }
    }

    /// Grass's interaction buffer (M6 W15b), which entity foliage reads too.
    pub(crate) fn trail(&self) -> &GrassTrail {
        &self.trail
    }

    pub(crate) fn trail_mut(&mut self) -> &mut GrassTrail {
        &mut self.trail
    }

    /// The last frame prepared never ran: the trail carries on from the last that did (M6 W15b).
    pub(crate) fn trail_frame_lost(&mut self) {
        self.trail.frame_lost();
    }

    /// The last frame prepared ran (the renderer's `settle_last_frame`).
    pub(crate) fn trail_frame_ran(&mut self) {
        self.trail.frame_ran();
    }

    /// Whether the last prepared frame's main view draws something of the field that can't test `Equal` against the
    /// scene prepass's depth (M6 W28a), so the frame keeps its own: a draw whose `Equal` twin or prepass piece isn't
    /// built (as before a warm-up's step is taken in), or an impostor where the frame draws none in the prepass
    /// ([`FieldSettings::impostor_prepass`]). Nothing drawn lacks nothing.
    pub(crate) fn main_lacks_twins(&self) -> bool {
        let weathered = self.gpu.weathered;
        let lacks = |draw: &FieldDraw| match draw.impostor {
            Some(_) => {
                !self.gpu.impostor_prepass
                    || self.impostor(ImpostorPiece::Prepass).is_none()
                    || self.impostor(ImpostorPiece::surface(weathered, MainDepth::FromPrepass)).is_none()
            }
            None => {
                let twin = FieldPiece::surface(draw.coverage, weathered, MainDepth::FromPrepass);
                self.pipeline(draw.format, twin).is_none()
                    || self.pipeline(draw.format, FieldPiece::Prepass(draw.coverage)).is_none()
            }
        };
        self.lists.draws[self.lists.main.clone()].iter().any(lacks)
    }

    pub(crate) fn stats(&self) -> FieldStats {
        self.lists.stats
    }

    /// The eyes of the cascades the last frame replayed (M6 S1g), as the renderer handed them over
    /// ([`FieldFrameInputs::replay_eyes`]).
    pub(crate) fn replay_eyes(&self) -> [Option<Vec3>; MAX_CASCADES] {
        self.lists.replay_eyes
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
        self.gpu.weathered = inputs.weathered;
        self.gpu.impostor_prepass = inputs.settings.impostor_prepass;
        // Every read of grass's buffer loads its texel only with the trail's half of the vertex work off (M6 W28e):
        // entity foliage's reads too, whether the field draws or not.
        self.trail.set_loads_all(queue, !inputs.settings.vertex.trail);
        let impostor_built = self.impostor_built();
        let lists = &mut self.lists;
        lists.begin();
        lists.replay_eyes = inputs.replay_eyes;
        let drawn = inputs.settings.enabled && !self.gpu.pipelines.is_empty();
        let Some((camera, size)) = inputs.camera.filter(|_| drawn) else {
            let cascades = inputs.cascades.iter().enumerate().filter(|(_, fit)| fit.is_some());
            // A balanced refit's second half draws none of the field's either (M6 S1f).
            lists.refit.live = false;
            lists.forget_levels(
                (cascades.fold(0, |bits, (index, _)| bits | 1 << index), replayed_mask(&inputs.replay_eyes)),
                inputs.settings.cast_masks,
            );
            return;
        };
        // Refilled in place, keeping each kind's lists' allocations.
        lists.resolved.resize_with(lists.kinds.len(), KindDraws::default);
        for (kind, resolved) in lists.kinds.iter().zip(&mut lists.resolved) {
            let record = inputs.meshes.records().get(kind.mesh.index());
            match record.filter(|_| inputs.meshes.is_current(kind.mesh)) {
                Some(record) => {
                    resolve(record, inputs.materials, resolved);
                    resolved.reach += inputs.push.margin((inputs.air)(record), 0);
                    // Drawn through its cards' material, framed by its bounds' sphere, once its pipeline is in.
                    let cards = resolved.levels.first().and_then(|level| {
                        let cut = level.iter().find(|submesh| submesh.coverage == Coverage::AlphaTest);
                        cut.or(level.first()).copied()
                    });
                    let drawn = kind.impostor.is_some() && impostor_built;
                    resolved.impostor = cards.filter(|_| drawn).map(|cards| (cards, record.bounds));
                }
                None => resolved.format = None,
            }
        }
        lists.follow_air(inputs.meshes, inputs.air, inputs.push);
        let tests = inputs.cascades.map(|fit| fit.map(|fit| move |sphere: &Sphere| fit.holds(sphere)));
        let first = inputs.refit.first.map(|(_, fit, _)| move |sphere: &Sphere| fit.holds(sphere));
        let kept = inputs.kept.map(|fit| fit.map(|fit| move |sphere: &Sphere| fit.holds(sphere)));
        let (spots, lights) = (inputs.spots, inputs.lights);
        let frame = CullFrame {
            // The main view's frustum, padded as the entities' is.
            frustum: Frustum::new(camera.proj * camera.view, size, PAD_PIXELS + 1.0),
            eye: camera.position,
            settings: inputs.settings,
            preview: inputs.preview,
            cut: inputs.cut,
            time: inputs.time,
            cascades: std::array::from_fn(|index| {
                tests[index].as_ref().map(|test| test as &dyn Fn(&Sphere) -> bool)
            }),
            regions: inputs.regions,
            replay_eyes: inputs.replay_eyes,
            refit: inputs.refit,
            first: first.as_ref().map(|test| test as &dyn Fn(&Sphere) -> bool),
            trail_reach: self.trail.reach(),
            kept: std::array::from_fn(|index| {
                kept[index].as_ref().map(|test| test as &dyn Fn(&Sphere) -> bool)
            }),
            cascade_starts: inputs.cascade_starts,
            spots,
            lights,
            sink_grid: inputs.sink_grid,
            trail: self.trail.area(),
            ground: inputs.ground,
        };
        lists.cull(&frame);
        lists.stats.cull_time = stopwatch.elapsed();
        let atlases = || lists.kinds.iter().filter_map(|kind| kind.impostor.as_ref());
        lists.stats.atlas_bytes = atlases().map(|atlas| atlas.bytes).sum();
        lists.stats.atlas_levels_skipped = atlases().map(|atlas| atlas.skipped).sum();
        self.upload(device, queue, inputs);
    }

    /// Writes the plants that arrived (M6 G2e: their ranges, or the whole after a lay-out), the runs and the draw
    /// blocks, and binds them.
    fn upload(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, inputs: &FieldFrameInputs<'_>) {
        let (lists, gpu) = (&mut self.lists, &mut self.gpu);
        if lists.draws.is_empty() {
            return;
        }
        if std::mem::take(&mut gpu.atlases_stale) {
            let group = |atlas: &FieldImpostor| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("foliage impostor atlas"),
                    layout: &gpu.atlas_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&atlas.albedo),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&atlas.surface),
                        },
                        wgpu::BindGroupEntry {
                            binding: 8,
                            resource: wgpu::BindingResource::Sampler(&atlas.sampler(device)),
                        },
                    ],
                })
            };
            gpu.atlases = lists.kinds.iter().map(|kind| kind.impostor.as_ref().map(group)).collect();
        }
        let storage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
        let size = lists.plants.capacity_bytes();
        let mut replaced = fit(device, &mut gpu.plants, "foliage field plants", size, storage);
        let (plants, stats) = (gpu.plants.as_ref().expect("fitted"), &mut lists.stats);
        lists.plants.flush(replaced, |offset, bytes| {
            queue.write_buffer(plants, offset, bytes);
            stats.plant_bytes_uploaded += bytes.len() as u64;
            stats.plant_writes += 1;
        });
        // The runs, then their tables (M6 W28e).
        let (runs, tables): (&[u8], &[u8]) =
            (bytemuck::cast_slice(&lists.runs), bytemuck::cast_slice(&lists.tables));
        let size = (runs.len() + tables.len()) as u64;
        replaced |= fit(device, &mut gpu.runs, "foliage field runs", size, storage);
        let buffer = gpu.runs.as_ref().expect("fitted");
        for (offset, bytes) in [(0, runs), (runs.len() as u64, tables)] {
            if !bytes.is_empty() {
                queue.write_buffer(buffer, offset, bytes);
            }
        }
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
        // A balanced refit's second half's buffers (M6 S1f), at the first first half.
        if inputs.refit.first.is_some() && gpu.held.is_none() {
            gpu.held = Some(HeldField::new(device, queue));
        }
        lists.stats.resident_bytes =
            [&gpu.plants, &gpu.runs, &gpu.blocks].into_iter().flatten().map(wgpu::Buffer::size).sum::<u64>()
                + gpu.held.as_ref().map_or(0, HeldField::bytes);
        let trail = self.trail.bindings();
        let bound = (inputs.foliage_materials, inputs.wind);
        let same = gpu.bound.as_ref().is_some_and(|(materials, wind, generation)| {
            (materials, wind) == bound && *generation == trail.generation
        });
        let held_made = gpu.held.as_ref().is_none_or(|held| held.group.is_some());
        if gpu.group.is_some() && same && !replaced && held_made {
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
        gpu.bound = Some((inputs.foliage_materials.clone(), inputs.wind.clone(), trail.generation));
        let group = |wind: &wgpu::Buffer, trail: [wgpu::BindGroupEntry<'_>; 3]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("foliage field"),
                layout: &gpu.group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: inputs.foliage_materials.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: FOLIAGE_WIND_BINDING,
                        resource: wind.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Buffer(block.clone()),
                    },
                    wgpu::BindGroupEntry { binding: 4, resource: whole(&gpu.runs) },
                    wgpu::BindGroupEntry { binding: 5, resource: whole(&gpu.plants) },
                ]
                .into_iter()
                .chain(trail)
                .collect::<Vec<_>>(),
            })
        };
        let groups = [group(inputs.wind, trail.entries(0)), group(inputs.wind, trail.entries(1))];
        let held = gpu.held.as_ref().map(|held| group(&held.wind, trail.entries_at_rest(&held.rest)));
        gpu.group = Some(groups);
        if let Some(made) = &mut gpu.held {
            made.group = held;
        }
    }

    /// The buffer a balanced refit's second half reads the wind from (M6 S1f), where this frame's first half kept a
    /// share for it: the renderer copies this frame's wind into it as it uploads the wind.
    pub(crate) fn wind_hold(&self) -> Option<&wgpu::Buffer> {
        self.gpu.held.as_ref().filter(|_| self.lists.kept_share).map(|held| &held.wind)
    }

    /// The field's draws in the frame's `view`, for recording.
    pub(crate) fn view(&self, view: FieldView) -> FieldPass<'_> {
        let range = match view {
            FieldView::Main(_) | FieldView::Prepass => self.lists.main.clone(),
            FieldView::Cascade(index) => self.lists.cascades[index].clone(),
            FieldView::Spot(tile) => self.lists.spots[tile].clone(),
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
        let drawn = submeshes.iter().filter(|submesh| submesh.index_count > 0);
        level.extend(drawn.filter_map(|submesh| {
            let material = materials.get(submesh.material.handle.index())?;
            if material.family != MaterialFamily::Foliage {
                return None;
            }
            let (variant, _) = mesh_draw(material.family, material.flags, false, false)?;
            Some(KindSubmesh {
                indices: (submesh.first_index, submesh.index_count),
                material: submesh.material.handle,
                slot: submesh.material.slot,
                mesh_slot: submesh.mesh_slot,
                coverage: variant.coverage,
                density: record.texel_density.of_draw(&record.lods, submesh.first_index),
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
            mesh_slot: proxy.mesh_slot,
            coverage: Coverage::Opaque,
            density: record.texel_density.of_draw(&record.lods, proxy.first_index),
        })
    });
    if into.levels.first().is_none_or(Vec::is_empty) {
        return;
    }
    into.format = Some(*format);
    into.first_vertex = *first_vertex;
    into.foliage = foliage;
    into.dequantize = record.dequantize;
    into.reach = cast_reach(record);
}

/// `list`'s index among `lists`, the frame's distinct ones (`index` finds them), added if it's new and
/// there's room for `room`: `None` where there isn't, whose chunk takes the empty list first among them.
fn list_index(
    lists: &mut Vec<ObjectLightList>,
    index: &mut HashMap<ObjectLightList, u32>,
    list: ObjectLightList,
    room: u32,
) -> Option<u32> {
    if list.is_empty() {
        return (!lists.is_empty()).then_some(0);
    }
    if let Some(&at) = index.get(&list) {
        return Some(at);
    }
    if lists.len() as u32 >= room {
        return None;
    }
    lists.push(list);
    index.insert(list, lists.len() as u32 - 1);
    Some(lists.len() as u32 - 1)
}

/// The first row among `tables` of the table of a group's `runs` over its `plants` (M6 W28e, [`FieldVertex::runs`]),
/// written now and counted in `count`; or [`NO_TABLE`] where the frame takes none, or where it has fewer than
/// [`TABLE_FROM`] runs (halving two finds the run as soon) or more than a word's 16 bits name.
fn table_of(vertex: FieldVertex, runs: &[Run], plants: u32, tables: &mut Vec<Run>, count: &mut u32) -> u32 {
    if !vertex.runs || !(TABLE_FROM..=TABLE_RUNS).contains(&(runs.len() as u32)) || plants == 0 {
        return NO_TABLE;
    }
    *count += 1;
    let at = tables.len() as u32;
    let buckets = plants.div_ceil(BUCKET);
    let (mut row, mut run) = ([0; 4], 0usize);
    for bucket in 0..buckets {
        row[(bucket % 4) as usize] = bucket_word(runs, plants, bucket, &mut run);
        if bucket % 4 == 3 || bucket + 1 == buckets {
            tables.push(std::mem::take(&mut row));
        }
    }
    at
}

/// Bucket `bucket`'s word in the table of a draw's `runs` over its `plants` (M6 W28e): the places among its runs
/// (each its first plant, then how many of the draw's come before it) of the runs holding the bucket's first plant (its
/// low 16 bits) and its last (its high 16), searched from `run` (a run at or before the first's, left at the last's).
/// Every plant of the bucket lies in a run between them, so `foliage.wgsl`'s `field_run`, halving those alone, finds
/// the run halving all of them finds: the last starting at or before it.
fn bucket_word(runs: &[Run], plants: u32, bucket: u32, run: &mut usize) -> u32 {
    let (first, last) = (bucket * BUCKET, (bucket * BUCKET + BUCKET - 1).min(plants.saturating_sub(1)));
    while *run + 1 < runs.len() && runs[*run + 1][1] <= first {
        *run += 1;
    }
    let low = *run;
    while *run + 1 < runs.len() && runs[*run + 1][1] <= last {
        *run += 1;
    }
    low as u32 | (*run as u32) << 16
}

/// Into `spans`, the runs of `plants` (a chunk's, the first of them `first` in the plant buffer) rooted nearer `eye`
/// across the ground than `reach`, each its first plant and count, in their order (M6 G11c); returns how many it left
/// out.
fn ring_spans(
    plants: &[FieldInstance],
    eye: Vec3,
    reach: f32,
    first: u32,
    spans: &mut Vec<(u8, [u32; 2])>,
) -> u32 {
    let mut left_out = 0;
    for (at, plant) in (first..).zip(plants) {
        let (x, z) = (plant.position[0] - eye.x, plant.position[2] - eye.z);
        if x * x + z * z >= reach * reach {
            left_out += 1;
            continue;
        }
        add_span(spans, 0, at);
    }
    left_out
}

/// Plant `at` into `spans` at grass level `level`: the last span's next plant at its level extends it.
fn add_span(spans: &mut Vec<(u8, [u32; 2])>, level: u8, at: u32) {
    match spans.last_mut() {
        Some((held, [start, count])) if *held == level && *start + *count == at => *count += 1,
        _ => spans.push((level, [at, 1])),
    }
}

/// Into `spans`, a ring grass chunk's `plants` (the first of them `first` in the plant buffer) under the grass levels
/// (M6 G11c, [`FieldSettings::grass_levels`]), each at its level by its root's distance from `eye` across the ground
/// ([`grass_level`]), in runs of neighbours at one level in their order, leaving out those the ring's last band thins
/// (a plant whose hash isn't under its share there, all of them past the ring of `ring` metres); returns how many it
/// left out. `across` is the nearest and farthest its roots' box comes: a chunk whose plants all stand at one level
/// short of the band lists whole.
fn grass_spans(
    plants: &[FieldInstance],
    eye: Vec3,
    ring: f32,
    across: [f32; 2],
    first: u32,
    spans: &mut Vec<(u8, [u32; 2])>,
) -> u32 {
    let [near, far] = across;
    let half = 0.5 * GRASS_LEVEL_BAND;
    let whole = far < ring - GRASS_FADE
        && GRASS_LEVELS.iter().all(|level| near > level.from + half || far <= level.from - half);
    if whole {
        let level = GRASS_LEVELS.iter().filter(|level| near > level.from + half).count() as u8;
        spans.push((level, [first, plants.len() as u32]));
        return 0;
    }
    let mut left_out = 0;
    for (at, plant) in (first..).zip(plants) {
        match grass_level(plant, eye, ring) {
            Some(level) => add_span(spans, level, at),
            None => left_out += 1,
        }
    }
    left_out
}

/// A ring grass plant's level under the grass levels (M6 G11c): how many of [`GRASS_LEVELS`]' distances its root lies
/// past from `eye` across the ground, each moved by its hash within [`GRASS_LEVEL_BAND`]; `None` where the ring's last
/// [`GRASS_FADE`] metres before `ring` thin it out (its other hash at or over its share there, the one
/// `field_grass_share` would shrink it by), which is every plant past the ring.
fn grass_level(plant: &FieldInstance, eye: Vec3, ring: f32) -> Option<u8> {
    let distance = (plant.position[0] - eye.x).hypot(plant.position[2] - eye.z);
    let (thin, shift) = plant_hashes(plant);
    if thin >= (ring - distance) / GRASS_FADE {
        return None;
    }
    let past = |level: &&GrassLevel| distance > level.from + (shift - 0.5) * GRASS_LEVEL_BAND;
    Some(GRASS_LEVELS.iter().filter(past).count() as u8)
}

/// A plant's two hashes, each from 0 to under 1 (M6 G11c), by its root's bits alone, so it draws the same on every
/// frame and from every eye.
fn plant_hashes(plant: &FieldInstance) -> (f32, f32) {
    let [x, _, z] = plant.position.map(f32::to_bits);
    let mut hash = (u64::from(x) << 32 | u64::from(z)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    hash ^= hash >> 32;
    let unit = |bits: u64| (bits & 0xff_ffff) as f32 / (1u32 << 24) as f32;
    (unit(hash >> 40), unit(hash >> 8))
}

/// How many of a grass submesh's `indices` a far level drawing `share` of its blades draws (M6 G11c): the first,
/// whole triangles wound both ways (six indices each, as the grass bake winds them), at least one.
fn grass_blades(indices: u32, share: f32) -> u32 {
    ((indices as f32 * share) as u32 / 6 * 6).clamp(6.min(indices), indices)
}

/// How far a plant of `record`'s mesh reaches past its root: its bounds at the largest scale.
fn cast_reach(record: &MeshRecord) -> f32 {
    (record.bounds.center.length() + record.bounds.radius) * MAX_SCALE
}

/// The sphere around a box, which a cascade or a spot tile tests a chunk by.
fn box_sphere(min: Vec3, max: Vec3) -> Sphere {
    Sphere { center: (min + max) * 0.5, radius: (max - min).length() * 0.5 }
}

/// [`box_sphere`] of a box as a pair.
fn box_sphere_of((min, max): (Vec3, Vec3)) -> Sphere {
    box_sphere(min, max)
}

/// The share of its sink a chunk's trees take at a mesh level within `band` ([`FieldLists::sink_ramp`]).
fn sink_ramp(band: [f32; 2], near: f32) -> f32 {
    let [from, to] = band;
    ((near - from) / (to - from).max(1.0)).clamp(0.0, 1.0)
}

/// `plants`' worst sink byte (M6 W28e): the deepest step (bits 0 to 4) at the least knee (bits 5 to 7) of those that
/// sink, so [`impostor_sink`] of it at a distance sinks no less than any of them at that distance or nearer; 0 where
/// none sinks.
fn worst_sink(plants: &[FieldInstance]) -> u8 {
    let sinking = plants.iter().map(|plant| plant.packed.to_le_bytes()[3]).filter(|byte| byte & 31 > 0);
    let (step, knee) =
        sinking.fold((0, u8::MAX), |(step, knee), byte| (step.max(byte & 31), knee.min(byte >> 5)));
    if step == 0 { 0 } else { (knee << 5) | step }
}

/// How deep a chunk's plants sink at most in the main view (M6 W28e): `worst` ([`worst_sink`]) read at its `roots`'
/// farthest from `eye` across the ground, at the frame's `sink_grid` (`foliage.wgsl` reads each plant's at its own
/// distance, which is no farther, and the sink only grows with distance).
fn deepest_sink(worst: u8, roots: (Vec3, Vec3), eye: Vec3, sink_grid: f32) -> f32 {
    let (low, high) = roots;
    let x = (eye.x - low.x).abs().max((high.x - eye.x).abs());
    let z = (eye.z - low.z).abs().max((high.z - eye.z).abs());
    impostor_sink(worst, x.hypot(z), sink_grid)
}

/// The box a view lists `chunk` by (M6 W28e): every vertex of its plants lies in it. Its roots grown by its kind's
/// reach (its mesh's bounds at [`MAX_SCALE`] and the frame's wind margin) and by what the volumes reaching it add
/// ([`Chunk::wind`], M6 Y1c), across the ground by the trail's furthest
/// push where the frame's trail can push its roots ([`TrailArea`], [`trail_shift`]: the trail lowers a vertex and never
/// below the lower of it and its root), and in the main view an impostor kind's (`main`: whether it draws as its
/// cards or may fade from them, and how deep its plants sink this frame at most, [`deepest_sink`]) by its cards'
/// corners, half the square's diagonal about its bounds' sphere out (√2 its radius, where its mesh reaches 1), and
/// down by that sink. A caster stands on its root and draws no card: `(false, 0.0)`.
fn listing_box(chunk: &Chunk, kind: &KindDraws, main: (bool, f32), trail: &TrailArea) -> (Vec3, Vec3) {
    let (cards, sink) = main;
    let card = kind.impostor.filter(|_| cards).map_or(0.0, |(_, bounds)| bounds.radius);
    let reach = kind.reach + chunk.wind + (std::f32::consts::SQRT_2 - 1.0) * card * MAX_SCALE;
    let (low, high) = chunk.roots;
    let pushed = trail.meets(Vec2::new(low.x, low.z), Vec2::new(high.x, high.z));
    let across = reach + if pushed { trail_shift(reach) } else { 0.0 };
    (low - Vec3::new(across, reach + sink, across), high + Vec3::new(across, reach, across))
}

/// Which of a frame's views a field pass draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldView {
    /// The main view, on the main pass's depth: its own, or the scene prepass's, testing `Equal` (M6 W28a).
    Main(MainDepth),
    Prepass,
    Cascade(usize),
    /// A spot light's tile (M6 G2d).
    Spot(usize),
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
        !self.draws.iter().any(|draw| self.draws(draw)) || self.field.gpu.group.is_none()
    }

    /// Whether it draws `draw`: an impostor in the main view always, in the scene prepass where the frame draws
    /// impostors there ([`FieldSettings::impostor_prepass`]) and their prepass piece is built (only where the main pass
    /// may test `Equal`, M6 W28a), and in no cascade or spot; every other draw in every view.
    fn draws(&self, draw: &FieldDraw) -> bool {
        match (draw.impostor, self.view) {
            (None, _) | (Some(_), FieldView::Main(_)) => true,
            (Some(_), FieldView::Prepass) => {
                self.field.gpu.impostor_prepass && self.field.impostor(ImpostorPiece::Prepass).is_some()
            }
            (Some(_), FieldView::Cascade(_) | FieldView::Spot(_)) => false,
        }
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
        let Some(groups) = self.field.gpu.group.as_ref().filter(|_| !self.draws.is_empty()) else { return };
        // A balanced refit's second half draws its share as its first half's frame had it (M6 S1f).
        let held = match (self.view, &self.field.gpu.held) {
            (FieldView::Cascade(index), Some(HeldField { group: Some(group), .. }))
                if self.field.lists.held_cascade == Some(index) =>
            {
                Some(group)
            }
            _ => None,
        };
        let group = held.unwrap_or(&groups[self.field.trail.current()]);
        if let Some(frame) = frame {
            pass.set_bind_group(0, frame, &[]);
        }
        // A weathered frame's main view draws through the weathered twins (M6 G4), and testing `Equal` against the
        // scene prepass's depth through the `Equal` twins (M6 W28a).
        let weathered = self.field.gpu.weathered;
        let view = self.view;
        let piece = |coverage| match view {
            FieldView::Main(depth) => FieldPiece::surface(coverage, weathered, depth),
            FieldView::Prepass => FieldPiece::Prepass(coverage),
            FieldView::Cascade(_) | FieldView::Spot(_) => FieldPiece::Caster(coverage),
        };
        let (kind, impostor) = match view {
            FieldView::Main(depth) => (MeshPass::Field, Some(ImpostorPiece::surface(weathered, depth))),
            FieldView::Prepass => {
                (MeshPass::FieldPrepass, self.field.gpu.impostor_prepass.then_some(ImpostorPiece::Prepass))
            }
            FieldView::Cascade(_) | FieldView::Spot(_) => (MeshPass::FieldShadow, None),
        };
        let impostor = impostor.and_then(|piece| self.field.impostor(piece));
        let meshes = draws.meshes;
        let mut counts = PassCounts::default();
        let mut bound: Option<(PositionFormat, Coverage)> = None;
        let mut material: Option<MaterialHandle> = None;
        let mut impostor_bound = false;
        for draw in self.draws {
            // An impostor (M6 W16): the main view's and the scene prepass's (M6 W28a), through its own pipeline, its
            // atlas at group 3.
            if let Some(kind) = draw.impostor {
                let atlas = self.field.gpu.atlases.get(kind as usize).and_then(Option::as_ref);
                let (Some(pipeline), Some(atlas)) = (impostor, atlas) else {
                    continue;
                };
                if !impostor_bound {
                    draws.set_pipeline(pass, pipeline);
                    (impostor_bound, bound) = (true, None);
                }
                pass.set_bind_group(3, atlas, &[]);
                material = None;
                let offset =
                    u32::try_from(u64::from(draw.block) * self.field.gpu.block_stride).unwrap_or(u32::MAX);
                pass.set_bind_group(2, group, &[offset]);
                pass.draw(draw.indices.clone(), 0..draw.plants);
                counts.mesh_call(draw.plants, draw.indices.len() as u32, draw.level, false);
                continue;
            }
            if bound != Some((draw.format, draw.coverage)) {
                let Some(pipeline) = self.field.pipeline(draw.format, piece(draw.coverage)) else { continue };
                draws.set_pipeline(pass, pipeline);
                (bound, impostor_bound) = (Some((draw.format, draw.coverage)), false);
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
        // Field lists have already culled their chunks. Each submitted plant counts per submesh.
        counts.considered = counts.instances;
        draws.counter.add(&counts);
    }
}

/// Binds the streams `kind` reads of `draw`'s mesh, from its first vertex.
fn bind_streams(pass: &mut wgpu::RenderPass<'_>, meshes: &MeshPool, kind: MeshPass, draw: &FieldDraw) {
    let slab = meshes.slab(draw.format);
    let vertex = u64::from(draw.first_vertex);
    pass.set_vertex_buffer(slot::POSITIONS, slab.positions().slice(vertex * slab.position_stride()..));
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
