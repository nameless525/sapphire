//! The frame's effects (M2 E2, spec §5.16): [`FramePacket::vfx`](crate::FramePacket), plain sprites
//! and ribbon points `sapphire_vfx` resolves (rule R4), drawn instanced. `shaders/vfx.wgsl` has the
//! shading. **Nothing here exists until a frame has effects:** no buffers, map or pipelines, no
//! pass and no draw (a GPU test counts them), and everything else about such a frame is what it was.
//! [`Renderer::prewarm_vfx`](crate::Renderer::prewarm_vfx) builds them ahead, so a game's first hit
//! doesn't compile its pipelines on the frame it lands.
//!
//! Ground decals (M5 L7, the `decal` module) are a family of their own here and the exception to what
//! follows: they draw in the main pass on every tier, right after the opaque surfaces, so this section's
//! rules, the after-resolve pass and the alpha draw are the sprites', ribbons' and meshes' alone.
//!
//! # Where they draw
//!
//! Effects are the frame's last world draw, **after every transparent surface and fog card**:
//! they're near and bright where mist is far and faint, and a spark behind a sheet of mist still
//! shows through it, as light does. On both paths below they come before post, so debug draw's
//! lines, which follow post, stay on top of them, as the overlay stays on top of those. Depending
//! on the tier:
//!
//! - **Without temporal AA** (phones, MSAA in tile memory) they end the main pass: its depth test,
//!   no new pass, and the MSAA target keeps them. Nothing can read that depth, so nothing fades
//!   softly into a surface: quads cut where they meet one, as fog cards do there, and the shapes'
//!   soft edges and dust's low opacity carry it.
//! - **Under temporal AA** (the desktop tiers) they draw **after the resolve**, in a pass of their
//!   own (the frame graph's [`PASS`]), before bloom and the tone curve, over the frame post reads
//!   next, loading it: the resolve's display frame, the history's twin it writes on such a frame,
//!   or with depth of field on, the focus composite's output (M6 F6, the `temporal` module). No
//!   frame is copied; before F6 they drew over a whole copy of the resolved frame, which a dev
//!   build's `--resolve-outputs separate` still does, to price it. The history must never hold
//!   them: the resolve's clip keeps a moving spark's first frame at a thirty-third of its light
//!   over a still world, whose zero velocity also takes away the responsive mask's say (it scales
//!   the moving cap), and a trail's new stretches sit still once drawn, so no true velocity helps.
//!   Reactivity would cost the world behind them its history, and each trail edge's crispness to
//!   the jitter. Drawn after the resolve they ghost not at all, cost the world nothing and stay
//!   crisp at the output's size, upsampled or not. They read the scene prepass's depth by hand
//!   there, four texels at a time, which is also what makes them soft.
//!
//! # Scene color's alpha
//!
//! Alpha 0 marks characters for post (M1 P2). A spark over a character should bloom as a spark
//! anywhere does, not by skin's higher threshold and lower strength, so wherever an effect covers a
//! pixel it raises the world's share by its coverage. Blending premultiplied light needs alpha for
//! itself, so the mask is a draw of its own, writing alpha alone, at the end of the main pass on
//! every tier (`VfxGpu`'s mask pipeline), only where post reads the mask; under temporal AA that's the
//! scene color post reads the mask from, and on phones the color draw leaves alpha alone.
//!
//! # Light
//!
//! An emissive color is relative to the display: the vertex stage divides it by the frame's
//! exposure, so a core is as bright against the tone curve at noon as at midnight, and only a lit
//! quad's light (dust) follows the hour, as an albedo under the frame's ambient and key light. Each
//! ends through the fog as `fogged_anywhere` has it, per vertex, since a particle is small and a frame stacks
//! many: an added light takes the fog's transmittance alone, as what's behind it has its fog
//! already, and whatever covers what's behind brings the fog's own light for that share.
//!
//! **The fog volumes, and the water's fog (M6 V17).** The sprites', the ribbons', the meshes' and the stateless
//! particles' colour pipelines take the fogged pipelines' own constants (`Renderer::fog_constants`), so mist on the
//! way to a spark dims it, and smoke in mist takes its colour, as a tree there does. They take them when the fogged
//! pipelines do (`Vfx::set_fog`): at a load that declares fog volumes or water, whose warm-up builds them so, or at
//! the first frame with either, which builds again those built; a tier change and a shader reload keep them. A
//! renderer that takes none builds what it did, and no pipeline is added: the constants are a pipeline's, never its
//! key's. The masks write coverage and no fog, so they take none. A tier may leave the volumes out
//! ([`FogVolumeSettings::after_resolve`]). The ground decals and footprints (`decal`, `stamp`) draw in the main
//! pass through builders of their own and still take the layers' fog alone (owed).
//!
//! # Order
//!
//! Instances are `sprites + ribbon points`, sprites back to front, sorted here each frame (premultiplied
//! quads that cover need it, and light doesn't mind), then ribbons. The sort, the count of the pixels they
//! shade (M6 B5, the `pixels` module) and the upload are the frame's only per-effect CPU work here; the
//! simulation's is `sapphire_vfx`'s, and §3.2 budgets the two of them together.
//!
//! They draw as one range, sprites then ribbons, **unless a sprite covers** (`additive` under 1: dust).
//! Then each ribbon's stretches behind that sprite must draw before it, or their light lands on top of a
//! surface that stands in front of them. A stretch can't move in the ribbon buffer, since it reads the
//! next point there, so the instances stay where they are and the frame draws them in ranges
//! (`plan_color_draws`): sprites up to a covering one, the stretches behind it, it and on, stretches
//! nearer than every covering sprite last. A ribbon that crosses a puff of dust takes a few ranges, and a
//! frame with no covering sprite or no ribbon still takes one. Draws are all that change: no pipeline,
//! bind group or buffer.
//!
//! - **A stretch goes by its four corners' mean depth,** like a streak by its middle: one long enough to
//!   pass through a sprite's plane falls wholly on one side of it. Trails sample often enough for this
//!   not to show.
//! - **Sprites of pure light aren't split by:** one in front of a ribbon draws under it and loses the
//!   ribbon's covering share of its light (`1 - additive`, 0.2 at most for a sword trail), where it
//!   should lose none. It's slight, and sparks over trails are what most frames hold, each worth a range.
//! - **The scene color's alpha mask stays one draw:** what it adds doesn't depend on its order.
//!
//! Sprites sort by their middles' depth along the view, not their distance from the eye: a quad
//! that faces the camera whole lies in a plane of one depth, and off to the side a nearer one's
//! middle can be the farther from the eye (review REN-001). A streak, turned about its axis, lies
//! across depths, so for it this is a good guess, and two that cross have no one right order.
//!
//! # Painted sheets
//!
//! A library whose emitters name painted sheets (M6 N4b, the `atlas` module) loads one effects atlas, a
//! texture array of its sheets' layers as cooked (BC5 or ASTC), through
//! [`Renderer::load_effect_atlas`](crate::Renderer::load_effect_atlas), and lets it go with
//! [`Renderer::release_effect_atlas`](crate::Renderer::release_effect_atlas). A sprite carrying a [`VfxSheetFrame`] of a resident atlas draws
//! through the **textured variant**: two pipelines more (color and mask), built from the same module with the
//! `VFX_SHEETS` constant on, a third texture in the textures group, and declared only where a library has
//! sheets. A frame with such a sprite draws all its sprites and ribbons through it, the painted ones sampling
//! their layer (grey banded under their color in three steps, coverage eroding by their alpha) and the rest
//! as their shapes; every other frame takes the plain pipelines, whose program is today's to the byte. One
//! atlas draws a frame: painted sprites naming another draw as their shapes.
//!
//! # Banded light
//!
//! A [banded](VfxLight::Banded) sprite (M6 N5) takes the key light in three hard steps rather than a lit one's smooth
//! share: read as a ball facing the camera, each pixel by how far its normal faces the light, so its terminator is a
//! painted line across it, and with the light behind it the edge of its coverage lit as a rim. It draws through the
//! **banded variant**: a colour pipeline more (and one more beside the textured variant's), built from the same module
//! with the `VFX_BANDED` constant on, declared only where a library takes banded light, its masks the ones without
//! bands (bands change no coverage). Its vertex stage writes such a sprite's ambient into its colour, its key light
//! into the `core` a sprite otherwise leaves dark, and the light's direction in the quad's frame into the
//! `cross_section` only ribbons read, so the varyings are the same. A frame with a banded sprite draws everything
//! through it, the rest as the pipelines without bands do; every other frame takes those, whose program is what it
//! was. Off, a banded sprite draws lit.
//!
//! A [banded](VfxRibbonPoint::banded) strip (M6 N6b: an emitter's ribbon or beam in banded light) takes the same light
//! across its width, read as a tube facing the camera, by the same terminator rule and rim, through the banded
//! variant's **ribbon path**: a colour pipeline more beside each banded one (two), built with `VFX_STRIP_BANDS` on as
//! well, declared only where a library has banded strips. A ribbon's `cross_section` is its own, so its vertex stage
//! writes a banded strip's albedo into its colour and the light's direction across it and toward the camera into its
//! `core`, which a banded strip doesn't read; its fragment stage lights it by the frame's ambient and key light. A
//! frame with a banded strip draws everything through it, the rest as the banded variant does; every other frame
//! takes the pipelines it took before, whose programs are what they were. A pipeline without the path draws a banded
//! strip emissive, its albedo as its light, which no frame reaches in practice: the path is built on first use where
//! nothing declared it. In a frame with a banded strip every fragment of the draw takes the ambient and two
//! derivatives per pixel (N5 takes its ambient per vertex): the `banded-strips` probe judges that cost.
//!
//! # Over froxel fog's grid
//!
//! On a frame that lights froxel fog's grid (M6 V14b, the `froxels` module's "Lookups"), its composite has added the
//! light each pixel's column gathered in front of the surface behind it, before the effects draw. A quad that covers
//! what's behind it (dust, smoke: `additive` under 1) hides that share of it, the light in front of the quad
//! included, so the sprites and ribbons draw through the **lookups variant**: a twin of each colour pipeline, its
//! vertex stage `vs_vfx_froxels`, which adds the light the grid gathered to each vertex's depth to the fog's own light
//! in front of it, for the share the quad covers. Light that adds to what's behind needs nothing: the light in front of
//! it is in the frame already, and its own is dimmed by the analytic fog's transmittance, equal to the grid's medium's,
//! a fog volume's included (M6 V17). Its group 2 adds the grid's gathered texture (binding 4) and lets
//! the vertex stage read the shapes' sampler. Built after the resolve alone, where a load declares froxels or a frame
//! first lights the grid; every other frame draws through the plain twins, whose pixels are as they were. The effect
//! meshes and the stateless particles keep the analytic fog alone (owed).
//!
//! # Mesh particles
//!
//! Particles drawn as shapes (M6 N7, `VfxFrame::mesh_particles`) are the effect meshes' (the `mesh` module): packed
//! beside the layers, sorted with them among the sprites, and drawn in runs of one shape and light, one instanced call
//! a run. Unlit ones take the layers' pipelines; banded ones the meshes' banded variant, a pipeline of its own
//! declared only where a library has banded mesh particles. A frame of sprites and layers alone draws as it did.
//!
//! # Debug views
//!
//! The views replay the main pass's meshes, and effects aren't meshes, so they don't show there.

use std::ops::Range;
use std::sync::{Arc, OnceLock};

pub(crate) mod atlas;
pub(crate) mod decal;
pub(crate) mod distortion;
#[cfg(test)]
mod gpu_tests;
pub(crate) mod mesh;
mod pixels;
pub(crate) mod stamp;
pub(crate) mod stateless;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_look::{
    VfxAtlasId, VfxFrame, VfxLight, VfxOwners, VfxRibbonPoint, VfxShape, VfxSheetFrame, VfxSprite, VfxStamp,
    VfxStats,
};
use sapphire_rhi::{TransientDesc, wgpu};

use crate::CameraData;
use crate::bind_cache::CachedBindGroup;
use crate::buffer::{self, GrowableBuffer};
use crate::counts::PassCounts;
use crate::fog::{FogVolumeSettings, late_constants};
use crate::graph::TextureId;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{DEPTH_FORMAT, SCENE_COLOR_FORMAT};
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};
use crate::view_cull::Frustum;
use atlas::{AtlasGpu, Atlases};
use decal::{DecalDraw, DecalGpu, DecalPipelines, DecalUpload, VfxDecals};
use distortion::{
    DistortionDraw, DistortionPipeline, DistortionResolution, DistortionUpload, VfxDistortions,
    WarmedDistortion,
};
use mesh::{ColorStep, MeshBind, MeshDraws, MeshPipelines, MeshUpload, VfxMeshes, WarmedMeshes};
use stamp::{StampDraw, StampGpu, StampPipeline, StampUpload, VfxStamps};
use stateless::{
    StatelessAfter, StatelessDraws, StatelessMain, StatelessPipelines, StatelessUpload, VfxStateless,
    WarmedStateless,
};

/// The frame graph's pass under temporal AA on a frame where the effects alone draw after the resolve, whose time
/// is their GPU cost, against spec §3.3's "Particles, distortion" (1.2 ms on Desktop-Low); where other families draw
/// there too they share a pass named for them all (M6 Y5c,
/// [`after_resolve::shared_pass`](crate::after_resolve::shared_pass)). Elsewhere they draw inside the main pass, and
/// comparing that pass's time with and without them is the only measure.
pub const PASS: &str = "vfx";

/// The measurement arm's copy of the frame the effects draw over (M6 F6, `ResolveOutputs::Separate`): a
/// pass of its own ahead of everything that draws after the resolve, which takes no timestamps on
/// Apple GPUs.
pub(crate) const COPY_PASS: &str = "vfx copy";

/// The name of the shader's constant: the pipeline draws over the resolved frame.
const AFTER_RESOLVE_CONSTANT: &str = "VFX_AFTER_RESOLVE";

/// The name of the shader's constant: the textured variant (M6 N4b), which reads the effects atlas.
const SHEETS_CONSTANT: &str = "VFX_SHEETS";

/// The name of the shader's constant: the banded variant (M6 N5), which lights banded quads in bands with a rim.
const BANDED_CONSTANT: &str = "VFX_BANDED";

/// The name of the shader's constant: the banded variant's ribbon path (M6 N6b), which lights banded strips in bands.
const STRIP_BANDS_CONSTANT: &str = "VFX_STRIP_BANDS";

/// The shapes' map, a side. The largest a shape draws is a hit's flash, about a third of a frame
/// at a blade's reach on a close camera.
const MAP_SIZE: u32 = 128;

/// The brightest color a quad may hold, in scene light: well above anything a document means, and
/// far from the half floats' limit once multiplied by coverage.
const COLOR_MAX: f32 = 1024.0;

/// What each instance buffer holds when first made: a duel's worth, so few frames grow them.
const INITIAL_ITEMS: u64 = 512;

/// What the frame's effects drew (rule R9), and what the simulation that made them holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VfxRenderStats {
    /// Sprites drawn in the last prepared frame.
    pub sprites: u32,
    /// Ribbon points drawn in the last prepared frame.
    pub ribbon_points: u32,
    /// Sprites, points and meshes left out because they weren't finite or didn't fit their buffer's limit.
    pub rejected: u32,
    /// Pipelines built, the sprites', the meshes' and the decals': 0 until a frame has effects, or
    /// [`Renderer::prewarm_vfx`](crate::Renderer::prewarm_vfx).
    pub pipelines: u32,
    /// Effect meshes drawn in the last prepared frame (M5 L5, the `mesh` module), mesh particles among them.
    pub meshes: u32,
    /// Of them, mesh particles (M6 N7): particles drawn as shapes, and the instanced calls their runs took in the
    /// colour draw, each a run of one shape and light between the sprites and layers.
    pub mesh_particles: u32,
    pub mesh_runs: u32,
    /// Ground decals drawn in the last prepared frame (M5 L7, the `decal` module), in the main pass.
    pub decals: u32,
    /// Footprints' stamps drawn in the last prepared frame (M6 V7, the `stamp` module), in the main pass, and their
    /// atlas's bytes on the GPU, made with their pipeline by a warm-up or the first stamp (about 5.6 MB on every
    /// tier), else 0.
    pub stamps: u32,
    pub stamp_atlas_bytes: u64,
    /// Bends drawn into the offsets in the last prepared frame (M5 L6, the `distortion` module), in its own pass:
    /// 0 on a tier without them, whatever the frame asked.
    pub distortions: u32,
    /// Particles' bends drawn into the offsets in the last prepared frame (M6 N13), after the meshes', in the same
    /// pass: 0 on a tier without bends.
    pub sprite_bends: u32,
    /// Bytes of instance data the last prepared frame uploads.
    pub bytes: u64,
    /// The ranges of instances the last prepared frame's color draws: one but where a ribbon must draw
    /// behind a sprite that covers, or a mesh between sprites (see the module docs).
    pub color_draws: u32,
    /// Whether they draw after temporal AA's resolve, in [`PASS`], rather than in the main pass.
    pub after_resolve: bool,
    /// Live effects the last prepared frame tested against the main view (M6 E1, `Vfx::test_view`): those with
    /// anything to draw. 0 with the test off (`RenderSettings::effects_view_test`), with no main view, and for a
    /// frame written with no bounds.
    pub effects_tested: u32,
    /// Of them, those wholly outside the main view, which drew nothing: no sprite, ribbon, mesh, decal or bend.
    pub effects_culled: u32,
    /// Sprites the last prepared frame drew as painted sheets' frames (M6 N4b, the `atlas` module): through the
    /// textured variant, which draws the rest of its sprites and ribbons too. A frame whose painted sprites name
    /// more than one atlas draws the first's (by name) and the others as their shapes.
    pub textured_sprites: u32,
    /// Sprites the last prepared frame drew as their shapes though they named a frame of a resident atlas: another
    /// atlas than the frame's, which has one binding for an atlas (M6 N4b). Their alpha, an erosion on a sheet,
    /// reads as a fade on a shape. 0 until two libraries' painted sprites share a frame.
    pub sheets_as_shapes: u32,
    /// The effects atlases resident (M6 N4b): their bytes on the GPU, at the levels they took, and their layers.
    pub atlas_bytes: u64,
    pub atlas_layers: u32,
    /// Sprites the last prepared frame lit in bands (M6 N5, `VfxLight::Banded`): through the banded variant, which
    /// draws the rest of its sprites and ribbons too, once it's built. The stepped ones are the simulation's count
    /// (`VfxStats::stepped_sprites`).
    pub banded_sprites: u32,
    /// Strips the last prepared frame lit in bands (M6 N6b, `VfxRibbonPoint::banded`): ribbons and beams, through the
    /// banded variant's ribbon path, which draws the rest of its sprites and ribbons too, once it's built.
    pub banded_strips: u32,
    /// The pixels the last recorded frame's sprites and ribbons shade, every layer counted (M6 B5, the `pixels`
    /// module): their quads' area through the view, cut to the frame, at the size they draw at. An estimate of the
    /// effects' fill, with no depth test and no mask draw; 0 on a frame with none, one prepared and not recorded,
    /// or one whose sprite pipeline isn't built yet, which draws none of them.
    pub pixels: u64,
    /// Of them, the appended world's (M6 N10, `VfxFrame::appended_from`): the world's own effects', which a stage
    /// writes after combat's; the rest are combat's. 0 on a frame one world wrote.
    pub world_pixels: u64,
    /// The pixels the last recorded frame's mesh particles (M6 N7) and stateless particles (M6 N8b) shade, every
    /// layer counted (M6 Z3, the `pixels` module), both worlds': beside [`Self::pixels`], not in it. A mesh
    /// particle counts its shape's mean silhouette at its scale and a stateless particle its quad, a sample of each
    /// instance's drawn slots read as the vertex stage does, each facing the eye and cut to the frame, at the size
    /// they draw at. 0 on a frame with none, or one whose pipeline isn't built yet.
    pub mesh_particle_pixels: u64,
    pub stateless_pixels: u64,
    /// Stateless instances the frame's effects worlds wrote (M6 N8b, the `stateless` module): each a playing copy
    /// of a stateless emitter, before the view test.
    pub stateless_written: u32,
    /// Of them, those the view test culled with their effect (M6 E1).
    pub stateless_culled: u32,
    /// Of the rest, those drawn, and those left out whole by the cap: the farthest, past the tier's particles
    /// (`RenderSettings::stateless_particles`) or `stateless::MAX_DRAWN_INSTANCES` instances.
    pub stateless_instances: u32,
    pub stateless_left_out: u32,
    /// The slots the stateless draw covers, every particle that can live in the drawn instances whether alive
    /// this frame or not, and those the cap left out: the farthest instances' (an instance's last slots first).
    pub stateless_particles: u32,
    pub stateless_particles_left_out: u32,
    /// The stateless particles' draws: one a frame with any, in the pass the effects draw in; 0 until their
    /// pipeline is built.
    pub stateless_draws: u32,
    /// Bytes of stateless emitters, looks and instances the last prepared frame uploads, part of [`Self::bytes`].
    pub stateless_bytes: u64,
    /// What the simulation reported with the frame.
    pub simulation: VfxStats,
}

impl VfxRenderStats {
    /// Whether the last prepared frame had live effects and the view test culled every one (M6 E1): it drew no
    /// effect, so under temporal AA it had no pass after the resolve and no display frame.
    pub fn all_culled(&self) -> bool {
        self.effects_tested > 0 && self.effects_culled == self.effects_tested
    }
}

/// A quad (`VfxSprite` in `vfx.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuVfxSprite {
    position: [f32; 3],
    half_width: f32,
    axis: [f32; 3],
    rotation: f32,
    color: [f32; 3],
    alpha: f32,
    half_length: f32,
    additive: f32,
    soft: f32,
    flags: u32,
}

/// A point of a ribbon (`VfxRibbonPoint` in `vfx.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuVfxRibbonPoint {
    base: [f32; 3],
    ends: u32,
    tip: [f32; 3],
    core_position: f32,
    color: [f32; 3],
    alpha: f32,
    core: [f32; 3],
    core_half_width: f32,
    glow_reach: f32,
    additive: f32,
    soft: f32,
    flags: u32,
}

/// `VfxUniforms` in `vfx.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GpuVfxUniforms {
    target_size: [f32; 4],
    sprite_count: u32,
    emissive: f32,
    padding: [f32; 2],
}

/// `GpuVfxSprite::flags`' bit for a lit quad (`VFX_LIT`).
const LIT: u32 = 256;

/// `GpuVfxSprite::flags`' bit for a quad lit in bands (M6 N5, `VFX_BANDED_FLAG`), beside [`LIT`]: a pipeline without
/// bands draws it lit.
const BANDED: u32 = 2048;

/// `GpuVfxRibbonPoint::flags`' bit for a point in banded light (M6 N6b, `VFX_RIBBON_BANDED`): a pipeline without the
/// ribbon path draws it emissive.
const RIBBON_BANDED: u32 = 1;

/// `GpuVfxSprite::flags`' bits for a painted sheet's frame (M6 N4b, `VFX_SHEET`, `VFX_COVERAGE_IN_ALPHA`): the
/// shape's byte stays, so the plain pipeline draws it as its shape, and its layer goes above `SHEET_LAYER_SHIFT`.
const SHEET: u32 = 512;
const COVERAGE_IN_ALPHA: u32 = 1024;
const SHEET_LAYER_SHIFT: u32 = 16;

/// `value` when it's finite and not negative, else 0, and at most `max`.
fn sane(value: f32, max: f32) -> f32 {
    value.max(0.0).min(max)
}

fn sane_color(color: Vec3) -> [f32; 3] {
    color.max(Vec3::ZERO).min(Vec3::splat(COLOR_MAX)).to_array()
}

/// The squared length under which a sprite's axis is packed as a unit vector: above `safe_normalize`'s 1e-12
/// (`frame.wgsl`), with room for rounding.
const SHORT_AXIS_SQUARED: f32 = 1e-10;

impl GpuVfxSprite {
    /// `sprite`, unless where it stands isn't finite: its colors and sizes are made safe, so nothing
    /// a document or a bad step wrote can reach bloom as an infinity.
    fn new(sprite: &VfxSprite) -> Option<Self> {
        if !sprite.position.is_finite() {
            return None;
        }
        let axis = match sprite.axis {
            axis if !axis.is_finite() => Vec3::ZERO,
            // Any length is a direction (a spark drag has all but stopped), but the shader's `safe_normalize` reads
            // one this short as none, which would leave the quad no area.
            axis if axis.length_squared() < SHORT_AXIS_SQUARED => axis.normalize_or_zero(),
            axis => axis,
        };
        let rotation = if sprite.rotation.is_finite() { sprite.rotation } else { 0.0 };
        let lit = match sprite.light {
            VfxLight::Emissive => 0,
            VfxLight::Lit => LIT,
            VfxLight::Banded => LIT | BANDED,
        };
        Some(Self {
            position: sprite.position.to_array(),
            half_width: sane(sprite.half_width, f32::MAX),
            axis: axis.to_array(),
            rotation,
            color: sane_color(sprite.color),
            alpha: sane(sprite.alpha, 1.0),
            half_length: sane(sprite.half_length, f32::MAX),
            additive: sane(sprite.additive, 1.0),
            soft: sane(sprite.soft, f32::MAX),
            flags: sprite.shape.layer() | lit,
        })
    }
}

impl GpuVfxSprite {
    /// It, showing `frame` if it names `atlas`, the frame's atlas, and a layer in it; as its shape otherwise. Says
    /// which.
    fn painted(mut self, frame: Option<VfxSheetFrame>, atlas: Option<&AtlasGpu>) -> (Self, bool) {
        let painted =
            frame.zip(atlas).filter(|(frame, atlas)| frame.atlas == atlas.id && atlas.holds(frame.layer));
        if let Some((frame, atlas)) = painted {
            let alpha = if atlas.coverage_in_alpha { COVERAGE_IN_ALPHA } else { 0 };
            self.flags |= SHEET | alpha | frame.layer << SHEET_LAYER_SHIFT;
        }
        (self, painted.is_some())
    }
}

impl GpuVfxRibbonPoint {
    /// `point`, unless its rails aren't finite: its colors are made safe as a sprite's are.
    fn new(point: &VfxRibbonPoint) -> Option<Self> {
        if !point.base.is_finite() || !point.tip.is_finite() {
            return None;
        }
        Some(Self {
            base: point.base.to_array(),
            ends: u32::from(point.ends),
            tip: point.tip.to_array(),
            core_position: sane(point.core_position, 1.0),
            color: sane_color(point.color),
            alpha: sane(point.alpha, 1.0),
            core: sane_color(point.core),
            core_half_width: sane(point.core_half_width, 1.0),
            glow_reach: sane(point.glow_reach, f32::MAX).max(1e-4),
            additive: sane(point.additive, 1.0),
            soft: sane(point.soft, f32::MAX),
            flags: if point.banded { RIBBON_BANDED } else { 0 },
        })
    }
}

/// Adds `points` to `packed`, but for those that can't draw. A stretch joins two points the list
/// holds side by side and nothing else: ribbons are told apart only by their `ends` marks, so the
/// point before one left out ends there, or the mark it carried would go with it and the next ribbon
/// would join on (review REN-002).
///
/// A point that faces the camera (M6 N6, `VfxRibbonPoint::half_width`: an emitter's ribbon or beam) gets its
/// rails here, across the way its ribbon runs there (from the point before it to the one after, of its own
/// ribbon) and the way to `eye`, so its strip turns to the camera along its length as a streak does; the shader
/// draws it as any other. Neighbours standing on it (a standing ribbon's newest two, read back a whole step) are
/// stepped past to the nearest that doesn't, a few at most; with none, it takes the side of the point before it.
/// Each side takes its sign from the stretch it closes: the same as the side before it across the plane through
/// that stretch and the eye, which the plane parts on screen, so the two rails of a stretch never cross, however
/// sharply it turns. Where either side lies in that plane (a stretch seen end on, none between points on one spot,
/// or a turn of about 180° as seen, where the side runs along the stretch), it keeps instead the sign of the side
/// before it, and there alone a stretch may pinch. Any sharp turn narrows the strip at its apex (to cos(θ/2) of its
/// width at a turn of θ as seen, the sides being the way's central differences); neither crosses.
fn pack_ribbon_points(points: &[VfxRibbonPoint], eye: Vec3, packed: &mut Vec<GpuVfxRibbonPoint>) {
    // Split before computing either tangent. A rejected neighbour is invisible from both sides.
    for strip in points.split(|point| {
        if point.faces_camera() {
            !(point.base.abs().max_element() + point.half_width).is_finite() || !point.base.is_finite()
        } else {
            !point.base.is_finite() || !point.tip.is_finite()
        }
    }) {
        pack_strip(strip, eye, packed);
    }
}

fn pack_strip(points: &[VfxRibbonPoint], eye: Vec3, packed: &mut Vec<GpuVfxRibbonPoint>) {
    let mut last: Option<(Vec3, Vec3)> = None;
    for (index, point) in points.iter().enumerate() {
        let railed;
        let point = if point.faces_camera() {
            let side =
                point.side(way_along(points, index), eye).or(last.map(|(_, side)| side)).unwrap_or(Vec3::X);
            let side = match last {
                Some((last_base, last_side))
                    if !same_way_across(point.base - last_base, eye - point.base, side, last_side) =>
                {
                    -side
                }
                _ => side,
            };
            last = (!point.ends).then_some((point.base, side));
            railed = point.railed_across(side);
            &railed
        } else {
            last = None;
            point
        };
        match GpuVfxRibbonPoint::new(point) {
            Some(point) => packed.push(point),
            None => {
                last = None;
                if let Some(last) = packed.last_mut() {
                    last.ends = 1;
                }
            }
        }
    }
    // A list cut short still ends.
    if let Some(last) = packed.last_mut() {
        last.ends = 1;
    }
}

fn banded_strips(points: &[GpuVfxRibbonPoint]) -> u32 {
    points
        .split_inclusive(|point| point.ends != 0)
        .filter(|strip| strip.iter().any(|point| point.flags & RIBBON_BANDED != 0))
        .count() as u32
}

/// Whether `side` lies across a stretch the same way as `last` (the side at its other end), its rails then apart on
/// screen: on the same side of the plane through the stretch (`stretch`, to this end) and the eye (`to_eye`, from this
/// end), or, where either lies in that plane or there's none, within a right angle of `last`.
fn same_way_across(stretch: Vec3, to_eye: Vec3, side: Vec3, last: Vec3) -> bool {
    // Sides are unit vectors: within a thousandth of the plane, the plane decides nothing.
    const IN_PLANE: f32 = 1e-3;
    let by_plane = stretch.cross(to_eye).try_normalize().and_then(|across| {
        let (here, there) = (side.dot(across), last.dot(across));
        (here.abs() > IN_PLANE && there.abs() > IN_PLANE).then_some(here.signum() == there.signum())
    });
    by_plane.unwrap_or(side.dot(last) >= 0.0)
}

/// The furthest a facing point's way is looked for past neighbours standing on it, each way.
const WAY_REACH: usize = 8;

/// The way the ribbon of the point at `index` runs there: from the nearest point before it that doesn't stand on it
/// to the nearest after it, of its own ribbon, [`WAY_REACH`] at most each way; zero where all of them stand on it.
fn way_along(points: &[VfxRibbonPoint], index: usize) -> Vec3 {
    let here = points[index].base;
    // Nearer than a thousandth of its half width, or a few of the rounding steps where it is (a zone's far reaches
    // round to a tenth of a millimetre), a neighbour gives no way: rounding's, not the ribbon's.
    let rounding = here.abs().max_element() * 4.0 * f32::EPSILON;
    let near = (points[index].half_width * 1e-3).max(1e-6).max(rounding);
    let apart = |other: &VfxRibbonPoint| other.base.distance(here) > near;
    let before =
        points[..index].iter().rev().take_while(|before| !before.ends).take(WAY_REACH).find(|p| apart(p));
    let after = if points[index].ends {
        None
    } else {
        // Up to and including its ribbon's last point.
        let rest = &points[index + 1..points.len().min(index + 1 + WAY_REACH)];
        let last = rest.iter().position(|after| after.ends).map_or(rest.len(), |end| end + 1);
        rest[..last].iter().find(|p| apart(p))
    };
    after.map_or(here, |after| after.base) - before.map_or(here, |before| before.base)
}

/// Appends to `out` those of `items` whose effect the view test saw (M6 E1, [`Vfx::test_view`]), in their order:
/// all of them where `owners` doesn't match them, and any whose owner is past the effects.
/// Their owners go to `out_owners` beside them (M6 N10: what each world's pixels are told apart by), and none where
/// `owners` doesn't match them.
fn keep<T: Copy>(
    items: &[T],
    owners: &[u16],
    seen: &[bool],
    (out, out_owners): (&mut Vec<T>, &mut Vec<u16>),
) {
    let Some(owners) = VfxOwners::of(owners, items.len()) else {
        out.extend_from_slice(items);
        return;
    };
    let shown = |owner: u16| seen.get(usize::from(owner)).copied().unwrap_or(true);
    for (item, &owner) in items.iter().zip(owners).filter(|&(_, &owner)| shown(owner)) {
        out.push(*item);
        out_owners.push(owner);
    }
}

/// What [`plan_color_draws`] works in, kept across frames so a warm frame allocates nothing.
#[derive(Debug, Default)]
struct DrawPlan {
    /// The ranges of instances the color draw takes, in order.
    draws: Vec<Range<u32>>,
    /// Each covering sprite's place among the sprites and its depth, back to front.
    covers: Vec<(u32, f32)>,
    /// Each ribbon point's stretch: how many covering sprites draw before it, and its place.
    stretches: Vec<(u32, u32)>,
}

impl DrawPlan {
    /// Adds `range` to the draws, onto the last where it follows on.
    fn push(&mut self, range: Range<u32>) {
        match self.draws.last_mut() {
            _ if range.is_empty() => {}
            Some(last) if last.end == range.start => last.end = range.end,
            _ => self.draws.push(range),
        }
    }
}

/// Plans the color draw of `sprites`, back to front, each with its `depths` entry's depth, and `points`,
/// as seen from `camera`: see the module docs. Stretches keep their list's order among those between the
/// same two covering sprites.
fn plan_color_draws(
    sprites: &[GpuVfxSprite],
    depths: &[(f32, u32)],
    points: &[GpuVfxRibbonPoint],
    camera: &CameraData,
    plan: &mut DrawPlan,
) {
    plan.draws.clear();
    plan.covers.clear();
    plan.stretches.clear();
    let sprite_count = sprites.len() as u32;
    plan.covers.extend(
        sprites
            .iter()
            .zip(depths)
            .enumerate()
            .filter(|(_, (sprite, _))| sprite.additive < 1.0 && sprite.alpha > 0.0)
            .map(|(place, (_, &(depth, _)))| (place as u32, depth)),
    );
    if plan.covers.is_empty() || points.is_empty() {
        plan.push(0..sprite_count + points.len() as u32);
        return;
    }
    let corners_depth = |point: &GpuVfxRibbonPoint| {
        camera.view_depth(Vec3::from(point.base)) + camera.view_depth(Vec3::from(point.tip))
    };
    // A ribbon's last point draws nothing, so it goes where the point before it does, to join its range.
    let mut gap = plan.covers.len() as u32;
    for (place, pair) in points.windows(2).enumerate() {
        if pair[0].ends == 0 {
            let depth = (corners_depth(&pair[0]) + corners_depth(&pair[1])) * 0.25;
            gap = plan.covers.partition_point(|&(_, cover)| cover >= depth) as u32;
        }
        plan.stretches.push((gap, place as u32));
    }
    plan.stretches.push((gap, points.len() as u32 - 1));
    plan.stretches.sort_unstable();
    let mut sprites_drawn = 0;
    let mut stretch = 0;
    for gap in 0..=plan.covers.len() {
        let next_cover = plan.covers.get(gap).map_or(sprite_count, |&(place, _)| place);
        plan.push(sprites_drawn..next_cover);
        sprites_drawn = next_cover;
        while let Some(&(_, place)) = plan.stretches.get(stretch).filter(|(at, _)| *at as usize == gap) {
            plan.push(sprite_count + place..sprite_count + place + 1);
            stretch += 1;
        }
    }
}

/// The map of the shapes' coverage at `level` of a square of `size`: `VfxShape::ALL`'s layers, each
/// a mean of the level above, down to one texel. Generated in code, so no art is involved.
fn generate_map(size: u32) -> Vec<Vec<Vec<u8>>> {
    VfxShape::ALL.into_iter().map(|shape| coverage_mips(size, |u, v| shape.coverage(u, v))).collect()
}

/// One square single-channel layer. Filter in floating point and quantize each level only once.
fn coverage_mips(size: u32, coverage: impl Fn(f32, f32) -> f32) -> Vec<Vec<u8>> {
    assert!(size.is_power_of_two());
    let levels = u32::BITS - size.leading_zeros();
    let mut mips: Vec<Vec<f32>> = Vec::with_capacity(levels as usize);
    let at = |index: u32| (index as f32 + 0.5) / size as f32;
    let top =
        (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).map(|(x, y)| coverage(at(x), at(y))).collect();
    mips.push(top);
    for level in 1..levels {
        let side = (size >> level).max(1) as usize;
        let above = &mips[level as usize - 1];
        let mut mip = Vec::with_capacity(side * side);
        for y in 0..side {
            for x in 0..side {
                let texel = |dx: usize, dy: usize| above[(2 * y + dy) * (2 * side) + 2 * x + dx];
                mip.push((texel(0, 0) + texel(1, 0) + texel(0, 1) + texel(1, 1)) * 0.25);
            }
        }
        mips.push(mip);
    }
    mips.into_iter().map(|mip| mip.into_iter().map(|value| (value * 255.0).round() as u8).collect()).collect()
}

/// What pipelines are built with: fixed for a renderer's life but for the fog's constants ([`Vfx::set_fog`]).
#[derive(Clone, Debug)]
struct Builder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    /// The textured variant's (M6 N4b): group 3 with the atlas.
    sheet_layout: wgpu::PipelineLayout,
    /// The lookups variant's (M6 V14b), plain and textured: group 2 with froxel fog's grid.
    lookup_layout: wgpu::PipelineLayout,
    sheet_lookup_layout: wgpu::PipelineLayout,
    /// Whether it builds the lookups variant (M6 V14b): its colour pipelines read the grid ([`Self::over_grid`]).
    lookups: bool,
    /// The main pass's sample count.
    samples: u32,
    /// The main pass's depth format (`pipelines::scene_depth_format`).
    depth_format: wgpu::TextureFormat,
    /// Effects draw after temporal AA's resolve.
    after_resolve: bool,
    /// The fog's constants its colour pipelines take (M6 V17, the module docs' "Fog").
    fog: FogConstants,
    builds: PipelineBuilds,
}

/// The fog's constants the fogged pipelines take (`Renderer::fog_constants`): the fog volumes' and the water's.
type FogConstants = Vec<(&'static str, f64)>;

/// The constants of `fog` a pipeline writing `write_mask` takes (M6 V17): all of them where it draws colour, and none
/// for a mask's, which writes coverage alone and no fog.
fn fog_of(
    fog: &FogConstants,
    write_mask: wgpu::ColorWrites,
) -> impl Iterator<Item = (&'static str, f64)> + '_ {
    fog.iter().copied().filter(move |_| write_mask.intersects(wgpu::ColorWrites::COLOR))
}

/// What blends premultiplied light over what's behind, and writes the color alone: its source alpha
/// belongs to the blend.
const COLOR_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// What raises scene color's alpha by the coverage: the mask draw's.
const MASK_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

impl Builder {
    /// A pipeline of `module`: `fragment`, over the resolved frame if `after_resolve` (one sample,
    /// no depth), otherwise in the main pass, at its sample count against its depth; the textured variant if
    /// `sheets` (M6 N4b), in its own family, and the banded variant if `banded` (M6 N5), in its own, with its ribbon
    /// path if `strips` too (M6 N6b).
    #[expect(clippy::too_many_arguments, reason = "each says how one of the variants differs")]
    fn pipeline(
        &self,
        module: &wgpu::ShaderModule,
        label: &'static str,
        fragment: &'static str,
        blend: wgpu::BlendState,
        write_mask: wgpu::ColorWrites,
        after_resolve: bool,
        (sheets, banded, strips): (bool, bool, bool),
    ) -> wgpu::RenderPipeline {
        let resolve = (AFTER_RESOLVE_CONSTANT, if after_resolve { 1.0 } else { 0.0 });
        // The plain pipelines set only the constant they always have, so their program is what it was; each variant
        // adds its own.
        let variants =
            [(SHEETS_CONSTANT, sheets), (BANDED_CONSTANT, banded), (STRIP_BANDS_CONSTANT, banded && strips)];
        let constants: Vec<(&str, f64)> = std::iter::once(resolve)
            .chain(variants.into_iter().filter(|&(_, on)| on).map(|(name, _)| (name, 1.0)))
            .chain(fog_of(&self.fog, write_mask))
            .collect();
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        let family = match (sheets, banded) {
            (_, true) => PipelineFamily::EffectBands,
            (true, false) => PipelineFamily::EffectSheets,
            (false, false) => PipelineFamily::Effects,
        };
        let layout = match (sheets, self.lookups) {
            (false, false) => &self.layout,
            (true, false) => &self.sheet_layout,
            (false, true) => &self.lookup_layout,
            (true, true) => &self.sheet_lookup_layout,
        };
        let vertex = if self.lookups { "vs_vfx_froxels" } else { "vs_vfx" };
        let depth = (!after_resolve).then(|| wgpu::DepthStencilState {
            format: self.depth_format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        });
        let samples = if after_resolve { 1 } else { self.samples };
        self.builds.render(
            &self.device,
            family,
            &wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vertex),
                    compilation_options: compilation_options.clone(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: depth,
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fragment),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_COLOR_FORMAT,
                        blend: Some(blend),
                        write_mask,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }

    fn color(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (write, resolve) = (wgpu::ColorWrites::COLOR, self.after_resolve);
        self.pipeline(module, "vfx", "fs_vfx", COLOR_BLEND, write, resolve, (false, false, false))
    }

    /// Always in the main pass, where scene color's alpha is.
    fn mask(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let write = wgpu::ColorWrites::ALPHA;
        self.pipeline(module, "vfx mask", "fs_vfx_mask", MASK_BLEND, write, false, (false, false, false))
    }

    /// [`Self::color`]'s textured variant (M6 N4b).
    fn sheet_color(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (write, resolve) = (wgpu::ColorWrites::COLOR, self.after_resolve);
        self.pipeline(module, "vfx sheets", "fs_vfx_sheet", COLOR_BLEND, write, resolve, (true, false, false))
    }

    /// [`Self::mask`]'s textured variant (M6 N4b).
    fn sheet_mask(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let write = wgpu::ColorWrites::ALPHA;
        let parts = (true, false, false);
        self.pipeline(module, "vfx sheets mask", "fs_vfx_sheet_mask", MASK_BLEND, write, false, parts)
    }

    /// [`Self::color`]'s banded variant (M6 N5). Banded light changes no coverage, so a banded frame's mask is the
    /// plain one's, or the textured one's.
    fn banded_color(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (write, resolve) = (wgpu::ColorWrites::COLOR, self.after_resolve);
        self.pipeline(
            module,
            "vfx banded",
            "fs_vfx_banded",
            COLOR_BLEND,
            write,
            resolve,
            (false, true, false),
        )
    }

    /// [`Self::banded_color`] with its ribbon path (M6 N6b): a frame with banded strips.
    fn strip_banded_color(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (write, resolve) = (wgpu::ColorWrites::COLOR, self.after_resolve);
        let parts = (false, true, true);
        self.pipeline(module, "vfx banded strips", "fs_vfx_banded", COLOR_BLEND, write, resolve, parts)
    }

    /// [`Self::sheet_color`]'s banded variant (M6 N5): a frame with painted sheets and banded light.
    fn sheet_banded_color(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (write, resolve) = (wgpu::ColorWrites::COLOR, self.after_resolve);
        let fragment = "fs_vfx_sheet_banded";
        self.pipeline(module, "vfx sheets banded", fragment, COLOR_BLEND, write, resolve, (true, true, false))
    }

    /// [`Self::sheet_banded_color`] with its ribbon path (M6 N6b): a frame with painted sheets and banded strips.
    fn sheet_strip_banded_color(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (write, resolve) = (wgpu::ColorWrites::COLOR, self.after_resolve);
        let (fragment, parts) = ("fs_vfx_sheet_banded", (true, true, true));
        self.pipeline(module, "vfx sheets banded strips", fragment, COLOR_BLEND, write, resolve, parts)
    }

    /// This builder for the lookups variant (M6 V14b): its colour pipelines read froxel fog's grid.
    fn over_grid(&self) -> Self {
        Self { lookups: true, ..self.clone() }
    }

    /// The pipeline `which` is, over froxel fog's grid if `lookups` (M6 V14b; colour pipelines only).
    fn build(&self, module: &wgpu::ShaderModule, which: Which, lookups: bool) -> wgpu::RenderPipeline {
        if lookups && !self.lookups {
            return self.over_grid().build(module, which, true);
        }
        match which {
            Which::Color => self.color(module),
            Which::Mask => self.mask(module),
            Which::SheetColor => self.sheet_color(module),
            Which::SheetMask => self.sheet_mask(module),
            Which::BandedColor => self.banded_color(module),
            Which::SheetBandedColor => self.sheet_banded_color(module),
            Which::StripBandedColor => self.strip_banded_color(module),
            Which::SheetStripBandedColor => self.sheet_strip_banded_color(module),
        }
    }
}

/// One of the sprites' pipelines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Color,
    Mask,
    SheetColor,
    SheetMask,
    BandedColor,
    SheetBandedColor,
    StripBandedColor,
    SheetStripBandedColor,
}

impl Which {
    const ALL: [Self; 8] = [
        Self::Color,
        Self::Mask,
        Self::SheetColor,
        Self::SheetMask,
        Self::BandedColor,
        Self::SheetBandedColor,
        Self::StripBandedColor,
        Self::SheetStripBandedColor,
    ];

    /// Whether it draws colour, which the lookups variant has a twin of (M6 V14b): every one but the masks.
    fn colours(self) -> bool {
        !matches!(self, Self::Mask | Self::SheetMask)
    }
}

/// The pipelines built so far, the sprites' and the meshes': what [`Vfx::rebuild`] builds. `None` is what
/// wasn't rebuilt, which [`Vfx::set_pipelines`] keeps.
#[derive(Clone, Debug, Default)]
pub(crate) struct VfxPipelines {
    sprites: Option<SpritePipelines>,
    meshes: Option<MeshPipelines>,
    decals: Option<DecalPipelines>,
    stamps: Option<StampPipeline>,
    distortion: Option<DistortionPipeline>,
    stateless: Option<StatelessPipelines>,
}

impl VfxPipelines {
    /// How many are built, for the shader builds' count.
    pub(crate) fn count(&self) -> u32 {
        self.sprites.as_ref().map_or(0, SpritePipelines::count)
            + self.meshes.as_ref().map_or(0, MeshPipelines::count)
            + self.decals.as_ref().map_or(0, |_| DecalPipelines::COUNT)
            + self.stamps.as_ref().map_or(0, |_| StampPipeline::COUNT)
            + self.distortion.as_ref().map_or(0, |_| DistortionPipeline::COUNT)
            + self.stateless.as_ref().map_or(0, StatelessPipelines::count)
    }
}

/// The sprites' pipelines built so far, and the module later ones come from: each of [`Which`], and the lookups
/// variant's twin of each colour one (M6 V14b).
#[derive(Clone, Debug)]
pub(crate) struct SpritePipelines {
    module: wgpu::ShaderModule,
    plain: [Option<wgpu::RenderPipeline>; Which::ALL.len()],
    lookups: [Option<wgpu::RenderPipeline>; Which::ALL.len()],
}

/// Which of the sprites' pipelines to build, or a frame wants (see [`VfxParts`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct SpriteParts {
    mask: bool,
    sheets: bool,
    banded: bool,
    strip_bands: bool,
    /// The lookups variant's twins of the colour pipelines (M6 V14b).
    lookups: bool,
}

impl SpriteParts {
    /// Each pipeline, over froxel fog's grid or not, that these want: an iterator, since `prepare` asks every frame
    /// with sprites.
    fn wanted(self) -> impl Iterator<Item = (Which, bool)> {
        let Self { mask, sheets, banded, strip_bands, lookups } = self;
        let plain = [
            (Which::Color, true),
            (Which::Mask, mask),
            (Which::SheetColor, sheets),
            (Which::SheetMask, sheets && mask),
            (Which::BandedColor, banded),
            (Which::SheetBandedColor, sheets && banded),
            (Which::StripBandedColor, strip_bands),
            (Which::SheetStripBandedColor, sheets && strip_bands),
        ];
        let wanted = plain.into_iter().filter(|&(_, wanted)| wanted).map(|(which, _)| which);
        wanted.flat_map(move |which| {
            [(which, false)].into_iter().chain((lookups && which.colours()).then_some((which, true)))
        })
    }
}

impl SpritePipelines {
    fn new(module: wgpu::ShaderModule) -> Self {
        Self { module, plain: Default::default(), lookups: Default::default() }
    }

    /// The pipeline `which`, over froxel fog's grid if `lookups`, if built.
    fn get(&self, which: Which, lookups: bool) -> Option<&wgpu::RenderPipeline> {
        (if lookups { &self.lookups } else { &self.plain })[which as usize].as_ref()
    }

    /// How many are built, for the shader builds' count.
    pub(crate) fn count(&self) -> u32 {
        self.plain.iter().chain(&self.lookups).map(|slot| u32::from(slot.is_some())).sum()
    }

    fn slot(&mut self, which: Which, lookups: bool) -> &mut Option<wgpu::RenderPipeline> {
        &mut (if lookups { &mut self.lookups } else { &mut self.plain })[which as usize]
    }

    /// Every pipeline built, over froxel fog's grid or not.
    fn built(&self) -> Vec<(Which, bool)> {
        let built = |lookups: bool| {
            Which::ALL
                .into_iter()
                .filter(move |&which| self.get(which, lookups).is_some())
                .map(move |which| (which, lookups))
        };
        built(false).chain(built(true)).collect()
    }

    /// Whether every pipeline `parts` ask for is built.
    fn holds(&self, parts: SpriteParts) -> bool {
        parts.wanted().all(|(which, lookups)| self.get(which, lookups).is_some())
    }

    /// Builds each of `wanted` ([`SpriteParts::wanted`]: the color pipeline and, with `mask`, the mask's, with
    /// `sheets` their textured variants (M6 N4b), and with `banded` the banded colour pipelines (M6 N5), and with
    /// `strip_bands` their ribbon path's (M6 N6b), and with `lookups` each colour pipeline's twin over froxel fog's
    /// grid (M6 V14b)), unless built, where `on` says.
    fn build_missing(&mut self, builder: &Builder, wanted: impl Iterator<Item = (Which, bool)>, on: BuildOn) {
        let missing: Vec<(Which, bool)> =
            wanted.filter(|&(which, lookups)| self.get(which, lookups).is_none()).collect();
        if missing.is_empty() {
            return;
        }
        let module = &self.module;
        let builds =
            missing.iter().map(|&(which, lookups)| move || builder.build(module, which, lookups)).collect();
        let built = on.run(builds);
        for ((which, lookups), pipeline) in missing.into_iter().zip(built) {
            *self.slot(which, lookups) = Some(pipeline);
        }
    }

    /// Drops every colour pipeline, over froxel fog's grid or not, and returns which: what to build again once the
    /// fog's constants change (M6 V17). The masks take none, so they stay.
    fn drop_colours(&mut self) -> Vec<(Which, bool)> {
        let colours: Vec<_> = self.built().into_iter().filter(|(which, _)| which.colours()).collect();
        for &(which, lookups) in &colours {
            *self.slot(which, lookups) = None;
        }
        colours
    }

    /// Its colour pipelines again with `builder`'s fog constants: `ahead`'s where a warm-up built them, and the rest
    /// where `on` says.
    fn refog(&mut self, builder: &Builder, ahead: Option<Self>, on: BuildOn) {
        let colours = self.drop_colours();
        if let Some(ahead) = ahead {
            self.adopt(ahead);
        }
        self.build_missing(builder, colours.into_iter(), on);
    }

    /// Takes `warmed`'s pipelines where its own are missing.
    fn adopt(&mut self, warmed: Self) {
        let Self { plain, lookups, .. } = warmed;
        for (slot, pipeline) in
            self.plain.iter_mut().chain(&mut self.lookups).zip(plain.into_iter().chain(lookups))
        {
            if slot.is_none() {
                *slot = pipeline;
            }
        }
    }
}

/// Shared by the render thread and its warm-up jobs. Either family can be the first or only user.
#[derive(Debug, Default)]
struct VfxResources {
    map: OnceLock<wgpu::TextureView>,
    meshes: OnceLock<(mesh::Shapes, wgpu::TextureView)>,
}

/// What makes effects' builder and layouts, on any thread ([`Vfx::build`], [`Vfx::warm`]).
struct VfxMaker {
    resources: Arc<VfxResources>,
    device: wgpu::Device,
    frame_layout: wgpu::BindGroupLayout,
    view_layout: wgpu::BindGroupLayout,
    samples: u32,
    depth_format: wgpu::TextureFormat,
    after_resolve: bool,
    /// The fog's constants the sprites', the meshes' and the stateless particles' builders take (M6 V17).
    fog: FogConstants,
    trenches: Option<(&'static str, f64)>,
    builds: PipelineBuilds,
}

impl VfxMaker {
    fn map(&self, queue: &wgpu::Queue) -> wgpu::TextureView {
        self.resources.map.get_or_init(|| upload_map(&self.device, queue)).clone()
    }

    fn meshes(&self, queue: &wgpu::Queue) -> (mesh::Shapes, wgpu::TextureView) {
        self.resources
            .meshes
            .get_or_init(|| (mesh::Shapes::new(&self.device), mesh::upload_patterns(&self.device, queue)))
            .clone()
    }

    fn builder(&self) -> (Builder, Layouts) {
        let device = &self.device;
        let layouts = Layouts::new(device);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vfx"),
            bind_group_layouts: &[
                Some(&self.frame_layout),
                Some(&self.view_layout),
                Some(&layouts.buffers),
                Some(&layouts.textures),
            ],
            immediate_size: 0,
        });
        let sheet_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vfx sheets"),
            bind_group_layouts: &[
                Some(&self.frame_layout),
                Some(&self.view_layout),
                Some(&layouts.buffers),
                Some(&layouts.sheet_textures),
            ],
            immediate_size: 0,
        });
        let lookup_layout = |textures, label| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[
                    Some(&self.frame_layout),
                    Some(&self.view_layout),
                    Some(&layouts.buffers_lookups),
                    Some(textures),
                ],
                immediate_size: 0,
            })
        };
        let builder = Builder {
            device: device.clone(),
            layout,
            sheet_layout,
            lookup_layout: lookup_layout(&layouts.textures, "vfx froxels"),
            sheet_lookup_layout: lookup_layout(&layouts.sheet_textures, "vfx sheets froxels"),
            lookups: false,
            samples: self.samples,
            depth_format: self.depth_format,
            after_resolve: self.after_resolve,
            fog: self.fog.clone(),
            builds: self.builds.clone(),
        };
        (builder, layouts)
    }
}

/// What a warm-up made of effects' first frame ([`Vfx::warm`]): the sprites' part and the meshes'.
#[derive(Debug)]
pub(crate) struct WarmedVfx {
    /// The fog's constants they were built with (M6 V17).
    fog: FogConstants,
    sprites: Option<WarmedSprites>,
    meshes: Option<WarmedMeshes>,
    decals: Option<Box<DecalGpu>>,
    stamps: Option<Box<StampGpu>>,
    distortion: Option<WarmedDistortion>,
    stateless: Option<WarmedStateless>,
}

/// Which of the effects' parts to build: the sprites' (with ribbons), the meshes' (M5 L5), the ground decals'
/// (M5 L7), the bends' (M5 L6, only on a tier with them), and with sprites or meshes the mask's pipeline, where
/// post reads scene color's alpha. With sprites, `sheets` builds their textured variant too (M6 N4b), and its mask
/// with `mask`; `banded` their banded colour pipelines (M6 N5), the textured one's too with `sheets`, and
/// `strip_bands` the banded variant's ribbon path's (M6 N6b), likewise. `stateless` builds the stateless particles'
/// pipeline (M6 N8b), and `stateless_sheets` its sheet variant. `stamps` builds the footprints' stamps' (M6 V7), with
/// their atlas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct VfxParts {
    pub sprites: bool,
    pub meshes: bool,
    pub decals: bool,
    pub stamps: bool,
    pub distortion: bool,
    pub mask: bool,
    pub sheets: bool,
    pub banded: bool,
    /// With `meshes`, the meshes' banded variant (M6 N7), for banded mesh particles.
    pub mesh_bands: bool,
    /// The banded variant's ribbon path (M6 N6b), for banded strips, whether or not any quad is banded (its own flag,
    /// not `banded`'s); its textured twin with `sheets`.
    pub strip_bands: bool,
    pub stateless: bool,
    pub stateless_sheets: bool,
    /// With `sprites`, the lookups variant (M6 V14b): the colour pipelines' twins over froxel fog's grid, for a frame
    /// that lights it. Built only after temporal AA's resolve.
    pub lookups: bool,
}

impl VfxParts {
    /// Whether it builds anything.
    pub(crate) fn any(self) -> bool {
        self.sprites || self.meshes || self.decals || self.stamps || self.distortion || self.stateless
    }

    /// The sprites' share.
    fn sprite_parts(self) -> SpriteParts {
        SpriteParts {
            mask: self.mask,
            sheets: self.sheets,
            banded: self.banded,
            strip_bands: self.strip_bands,
            lookups: self.lookups,
        }
    }
}

/// What a warm-up made of the sprites' first frame: all of it, or the pipelines missing.
#[derive(Debug)]
pub(crate) enum WarmedSprites {
    Made(Box<VfxGpu>),
    Pipelines(SpritePipelines),
}

impl WarmedSprites {
    fn pipelines(self) -> SpritePipelines {
        match self {
            Self::Made(made) => made.pipelines,
            Self::Pipelines(pipelines) => pipelines,
        }
    }
}

/// Everything effects make when they're first drawn.
#[derive(Debug)]
pub(crate) struct VfxGpu {
    builder: Builder,
    pipelines: SpritePipelines,
    sprites: GrowableBuffer,
    ribbon: GrowableBuffer,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// Group 2's layout: the instance buffers, the uniforms and the sampler.
    buffers_layout: wgpu::BindGroupLayout,
    /// Group 2, made again when a buffer grows.
    buffers_group: wgpu::BindGroup,
    /// The lookups variant's group 2 (M6 V14b): its layout, and the group with froxel fog's grid and the view of it
    /// it was made with, made when a frame first draws over the grid and again when a buffer grows.
    buffers_lookups_layout: wgpu::BindGroupLayout,
    lookups_group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    /// Group 3's layout: the map and the depth it reads.
    textures_layout: wgpu::BindGroupLayout,
    map: wgpu::TextureView,
    /// Group 3 with a 1×1 depth stand-in nothing reads: the main pass's draws.
    main_group: wgpu::BindGroup,
    /// Group 3 with the scene prepass's depth, the history pair's two.
    depth_groups: CachedBindGroup<3>,
    /// The textured variant's group 3 (M6 N4b): its layout, with the atlas the frame draws through, and its groups
    /// as the plain ones are, made when a frame first draws a sheet and again when its atlas changes.
    sheet_textures_layout: wgpu::BindGroupLayout,
    stand_in: wgpu::TextureView,
    sheet_main_groups: CachedBindGroup<3>,
    sheet_depth_groups: CachedBindGroup<3>,
}

/// What groups 2 and 3 are laid out as, group 3 for the textured variant (M6 N4b) and group 2 for the lookups
/// variant (M6 V14b).
#[derive(Debug)]
struct Layouts {
    buffers: wgpu::BindGroupLayout,
    buffers_lookups: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
    sheet_textures: wgpu::BindGroupLayout,
}

impl Layouts {
    fn new(device: &wgpu::Device) -> Self {
        use wgpu::ShaderStages as S;
        let storage = |binding, size: usize| wgpu::BindGroupLayoutEntry {
            binding,
            // The fragment stage's storage buffers are all taken (`frame.wgsl`).
            visibility: S::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        };
        let uniforms = wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: S::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: wgpu::BufferSize::new(size_of::<GpuVfxUniforms>() as u64),
            },
            count: None,
        };
        let sampler = |visibility| wgpu::BindGroupLayoutEntry {
            binding: 3,
            visibility,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let sprites = storage(0, size_of::<GpuVfxSprite>());
        let ribbon = storage(1, size_of::<GpuVfxRibbonPoint>());
        let buffers = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx buffers"),
            entries: &[sprites, ribbon, uniforms, sampler(S::FRAGMENT)],
        });
        // The lookups variant's (M6 V14b): its vertex stage reads froxel fog's grid through the shapes' sampler.
        let grid = wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility: S::VERTEX,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        };
        let buffers_lookups = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("vfx buffers froxels"),
            entries: &[sprites, ribbon, uniforms, sampler(S::VERTEX_FRAGMENT), grid],
        });
        let (textures, sheet_textures) = texture_layouts(device);
        Self { buffers, buffers_lookups, textures, sheet_textures }
    }
}

/// Group 3's layouts, the map and the depth it reads, and the textured variant's with the atlas (M6 N4b): the
/// sprites' and the stateless particles' (M6 N8b, the `stateless` module) alike.
fn texture_layouts(device: &wgpu::Device) -> (wgpu::BindGroupLayout, wgpu::BindGroupLayout) {
    use wgpu::ShaderStages as S;
    let array = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: S::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    };
    let depth = wgpu::BindGroupLayoutEntry {
        binding: 1,
        visibility: S::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx textures"),
        entries: &[array(0), depth],
    });
    let sheet_textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx sheet textures"),
        entries: &[array(0), depth, array(2)],
    });
    (textures, sheet_textures)
}

/// The shapes' map, on the GPU, every level uploaded.
fn upload_map(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let levels = generate_map(MAP_SIZE);
    let mip_level_count = levels[0].len() as u32;
    let map = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vfx shapes"),
        size: wgpu::Extent3d {
            width: MAP_SIZE,
            height: MAP_SIZE,
            depth_or_array_layers: VfxShape::ALL.len() as u32,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, mips) in levels.iter().enumerate() {
        for (level, texels) in mips.iter().enumerate() {
            let side = (MAP_SIZE >> level).max(1);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &map,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer as u32 },
                    aspect: wgpu::TextureAspect::All,
                },
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
        }
    }
    map.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

impl VfxGpu {
    fn new(
        maker: &VfxMaker,
        queue: &wgpu::Queue,
        builder: Builder,
        pipelines: SpritePipelines,
        layouts: Layouts,
    ) -> Self {
        let device = &maker.device;
        let limit = device.limits().max_storage_buffer_binding_size;
        let storage = |label, item: usize| {
            let capacity = INITIAL_ITEMS * item as u64;
            GrowableBuffer::new(device, label, wgpu::BufferUsages::STORAGE, capacity, limit)
        };
        let sprites = storage("vfx sprites", size_of::<GpuVfxSprite>());
        let ribbon = storage("vfx ribbon", size_of::<GpuVfxRibbonPoint>());
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx uniforms"),
            size: size_of::<GpuVfxUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx shapes"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let map = maker.map(queue);
        let stand_in = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("vfx depth stand-in"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let main_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx textures"),
            layout: &layouts.textures,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&map) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&stand_in) },
            ],
        });
        let buffers_group =
            buffers_group(device, &layouts.buffers, sprites.buffer(), ribbon.buffer(), &uniforms, &sampler);
        Self {
            builder,
            pipelines,
            sprites,
            ribbon,
            uniforms,
            sampler,
            buffers_layout: layouts.buffers,
            buffers_group,
            buffers_lookups_layout: layouts.buffers_lookups,
            lookups_group: None,
            textures_layout: layouts.textures,
            map,
            main_group,
            depth_groups: CachedBindGroup::default(),
            sheet_textures_layout: layouts.sheet_textures,
            stand_in,
            sheet_main_groups: CachedBindGroup::default(),
            sheet_depth_groups: CachedBindGroup::default(),
        }
    }
}

fn buffers_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    sprites: &wgpu::Buffer,
    ribbon: &wgpu::Buffer,
    uniforms: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vfx buffers"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: sprites.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: ribbon.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

/// The lookups variant's group 2 (M6 V14b): [`buffers_group`]'s, with froxel fog's gathered texture.
fn lookups_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    (sprites, ribbon, uniforms): (&wgpu::Buffer, &wgpu::Buffer, &wgpu::Buffer),
    (sampler, grid): (&wgpu::Sampler, &wgpu::TextureView),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vfx buffers froxels"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: sprites.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: ribbon.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(sampler) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(grid) },
        ],
    })
}

/// The frame's effects' share of the renderer.
#[derive(Debug)]
pub(crate) struct Vfx {
    resources: Arc<VfxResources>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    frame_layout: wgpu::BindGroupLayout,
    view_layout: wgpu::BindGroupLayout,
    samples: u32,
    /// The main pass's depth format (`pipelines::scene_depth_format`).
    depth_format: wgpu::TextureFormat,
    after_resolve: bool,
    /// The fog's constants the parts' colour pipelines take (M6 V17), and whether the tier lets them take the fog
    /// volumes' ([`FogVolumeSettings::after_resolve`]).
    fog: FogConstants,
    takes_volumes: bool,
    /// The footprints' stamps' trenches constant (M6 V8b, `SnowPressSettings::trench_constant`).
    trenches: Option<(&'static str, f64)>,
    builds: PipelineBuilds,
    gpu: Option<Box<VfxGpu>>,
    /// The meshes' part (M5 L5), with its own resources, made only for a mesh.
    meshes: VfxMeshes,
    /// The ground decals' part (M5 L7), made only for a decal.
    decals: VfxDecals,
    /// The footprints' stamps' part (M6 V7), made only for a stamp.
    stamps: VfxStamps,
    /// The bends' part (M5 L6), made only for a bend on a tier with them.
    distortions: VfxDistortions,
    /// The stateless particles' part (M6 N8b), made only for a stateless instance, and the most particles it
    /// draws (`RenderSettings::stateless_particles`).
    stateless: VfxStateless,
    stateless_cap: u32,
    /// The libraries' effects atlases (M6 N4b), and the one this frame's painted sprites draw through.
    atlases: Atlases,
    frame_atlas: Option<VfxAtlasId>,
    /// Whether a frame has drawn painted sprites as shapes, for want of a second binding: logged once.
    told_sheets_as_shapes: bool,
    /// This frame's sprites from back to front, and the sort's keys, kept across frames so a warm
    /// frame allocates nothing.
    sprites: Vec<GpuVfxSprite>,
    order: Vec<(f32, u32)>,
    points: Vec<GpuVfxRibbonPoint>,
    /// Whether each of [`Self::sprites`] is the appended world's (M6 N10, `VfxFrame::appended_from`), and where that
    /// world's ribbon points start among [`Self::points`]: what its pixels are counted apart by.
    sprite_worlds: Vec<bool>,
    points_from: usize,
    /// The sprites' and ribbons' ranges of instances.
    plan: DrawPlan,
    /// The drawn sprites' view depths, back to front, and the color draw's steps with the meshes among them.
    sprite_depths: Vec<f32>,
    steps: Vec<ColorStep>,
    /// The reciprocal of the frame's exposure.
    emissive: f32,
    /// The frame's post reads scene color's alpha.
    mask_read: bool,
    /// The frame lights froxel fog's grid, after temporal AA's resolve: the sprites draw through the lookups variant
    /// (M6 V14b).
    over_grid: bool,
    /// The share of the frame the prepared sprites and ribbons shade (the `pixels` module), all of them and the
    /// appended world's, which the record turns into [`VfxRenderStats::pixels`] and `world_pixels` at the size they
    /// draw at.
    screen_share: [f64; 2],
    /// The share of the frame the prepared mesh particles shade (M6 Z3, the `pixels` module), which the record
    /// turns into [`VfxRenderStats::mesh_particle_pixels`].
    mesh_particle_share: f64,
    /// This frame's view test (M6 E1, [`Self::test_view`]): whether each of the frame's effects meets the main view,
    /// and the frame without those it culled, which stands for the frame when `culled` says so.
    seen: Vec<bool>,
    kept: VfxFrame,
    culled: bool,
    /// What the last view test took on the CPU, the copy of what it kept included (M6 E1): a reading, kept apart
    /// from the counters (`RenderTimings`).
    view_test: std::time::Duration,
    stats: VfxRenderStats,
}

impl Vfx {
    /// Holds what later frames need to make its resources, and makes none of them: a renderer that
    /// never draws an effect never pays for one.
    /// `frame_layout` is the world's frame group's ([`FrameGroup::World`](crate::pipelines::FrameGroup::World)), and
    /// `trenches` the constant its footprints' stamps read the snow's trenches by (M6 V8b).
    pub(crate) fn new(
        gpu: &sapphire_rhi::GpuContext,
        [frame_layout, view_layout]: [&wgpu::BindGroupLayout; 2],
        (samples, depth_format): (u32, wgpu::TextureFormat),
        after_resolve: bool,
        (distortion, trenches): (DistortionResolution, Option<(&'static str, f64)>),
        fog_volumes: FogVolumeSettings,
        builds: &PipelineBuilds,
    ) -> Self {
        Self {
            resources: Arc::default(),
            device: gpu.device().clone(),
            queue: gpu.queue().clone(),
            frame_layout: frame_layout.clone(),
            view_layout: view_layout.clone(),
            samples,
            depth_format,
            after_resolve,
            fog: FogConstants::new(),
            takes_volumes: fog_volumes.after_resolve.effects,
            trenches,
            builds: builds.clone(),
            gpu: None,
            meshes: VfxMeshes::default(),
            decals: VfxDecals::default(),
            stamps: VfxStamps::default(),
            distortions: VfxDistortions::new(distortion),
            stateless: VfxStateless::default(),
            stateless_cap: stateless::DEFAULT_PARTICLES,
            atlases: Atlases::default(),
            frame_atlas: None,
            told_sheets_as_shapes: false,
            sprites: Vec::new(),
            order: Vec::new(),
            points: Vec::new(),
            plan: DrawPlan::default(),
            sprite_depths: Vec::new(),
            steps: Vec::new(),
            emissive: 1.0,
            mask_read: false,
            over_grid: false,
            sprite_worlds: Vec::new(),
            points_from: 0,
            screen_share: [0.0; 2],
            mesh_particle_share: 0.0,
            seen: Vec::new(),
            kept: VfxFrame::default(),
            culled: false,
            view_test: std::time::Duration::ZERO,
            stats: VfxRenderStats { after_resolve, ..VfxRenderStats::default() },
        }
    }

    /// Makes what the first effect of each part in `parts` needs, and the pipelines it draws through (`mask`
    /// too, if post reads scene color's alpha), that aren't built yet. Off the frame where it can be
    /// ([`Self::warm`], [`Renderer::prewarm_vfx`](crate::Renderer::prewarm_vfx)): on the frame thread otherwise.
    pub(crate) fn build(&mut self, sources: &ShaderSources, parts: VfxParts, on: BuildOn) {
        if parts.sprites {
            if self.gpu.is_none() {
                let maker = self.maker();
                let (builder, layouts) = maker.builder();
                let module = shaders::module(&self.device, Program::Vfx, sources);
                let pipelines = SpritePipelines::new(module);
                self.gpu = Some(Box::new(VfxGpu::new(&maker, &self.queue, builder, pipelines, layouts)));
            }
            let gpu = self.gpu.as_mut().expect("made above");
            gpu.pipelines.build_missing(&gpu.builder, parts.sprite_parts().wanted(), on);
        }
        if parts.meshes {
            self.meshes.build(&self.maker(), &self.queue, sources, (parts.mask, parts.mesh_bands), on);
        }
        if parts.decals {
            self.decals.build(&self.maker(), sources, on);
        }
        if parts.stamps {
            self.stamps.build(&self.maker(), &self.queue, sources, on);
        }
        if parts.distortion {
            self.distortions.build(&self.maker(), &self.queue, sources, on);
        }
        if parts.stateless {
            self.stateless.build(&self.maker(), &self.queue, sources, parts.stateless_sheets, on);
        }
        self.count_pipelines();
    }

    /// Takes the fogged pipelines' fog `constants` (M6 V17: the first frame with fog volumes or under water, or a
    /// load that declared either) from now on, and builds every colour pipeline built so far again with them, the
    /// sprites', the meshes' and the stateless particles', where `on` says. Builds nothing once they have them.
    pub(crate) fn set_fog(&mut self, constants: &[(&'static str, f64)], on: BuildOn) {
        let fog = late_constants(constants, self.takes_volumes);
        if self.fog != fog {
            self.refog(fog, (None, None, None), on);
            self.count_pipelines();
        }
    }

    /// Every part's colour pipelines built so far again with `fog`: those a warm-up built `ahead`, and the rest where
    /// `on` says.
    fn refog(
        &mut self,
        fog: FogConstants,
        ahead: (Option<SpritePipelines>, Option<MeshPipelines>, Option<StatelessPipelines>),
        on: BuildOn,
    ) {
        if let Some(gpu) = &mut self.gpu {
            gpu.builder.fog.clone_from(&fog);
            gpu.pipelines.refog(&gpu.builder, ahead.0, on);
        }
        self.meshes.refog(&fog, ahead.1, on);
        self.stateless.refog(&fog, ahead.2, on);
        self.fog = fog;
    }

    fn count_pipelines(&mut self) {
        self.stats.pipelines = self.gpu.as_ref().map_or(0, |gpu| gpu.pipelines.count())
            + self.meshes.pipelines()
            + self.decals.pipelines()
            + self.stamps.pipelines()
            + self.distortions.pipelines()
            + self.stateless.pipelines();
    }

    /// The most stateless particles a frame draws (M6 N8b, `RenderSettings::stateless_particles`).
    pub(crate) fn set_stateless_particles(&mut self, cap: u32) {
        self.stateless_cap = cap;
    }

    /// Whether `frame`'s bends draw (M5 L6): the tier has them (off draws no bend, whatever a frame asks) and one
    /// of them packs, as [`Self::prepare`] will pack them. Post decides its composite by it before effects
    /// prepare, so a frame whose bends were all rejected (a transform that isn't finite) draws the plain
    /// composite, the one post then builds.
    pub(crate) fn bends_draw(&self, frame: &VfxFrame) -> bool {
        let drawn = self.drawn(frame);
        self.distortions.draw(&drawn.distortions, &drawn.sprite_bends)
    }

    /// The view test (M6 E1): each of `frame`'s live effects whose bound (`VfxFrame::effects`) lies wholly outside
    /// `view`, the main view's frustum, contributes nothing to this frame, no sprite, ribbon, mesh, decal or bend,
    /// in [`Self::bends_draw`] and [`Self::prepare`] alike, which the renderer calls after it. A frame whose effects
    /// are all culled draws as one with none: no pass after the resolve, so no display frame (M6 F6's predicate).
    /// What it keeps keeps its order, so the effects in view draw exactly as they would with the rest beside
    /// them. `None` tests nothing: today's path, with no copy. Things no effect owns (a frame written by hand, a
    /// list a caller cleared after writing it) always stay. Allocates nothing once its lists have held as much.
    pub(crate) fn test_view(&mut self, frame: &VfxFrame, view: Option<&Frustum>) {
        profiling::scope!("Vfx::test_view");
        let stopwatch = sapphire_time::Stopwatch::start();
        self.test_view_untimed(frame, view);
        self.view_test = stopwatch.elapsed();
    }

    /// What the last [`Self::test_view`] took on the CPU.
    pub(crate) fn view_test_time(&self) -> std::time::Duration {
        self.view_test
    }

    /// [`Self::test_view`], untimed.
    fn test_view_untimed(&mut self, frame: &VfxFrame, view: Option<&Frustum>) {
        self.culled = false;
        self.seen.clear();
        self.stats.effects_tested = 0;
        self.stats.effects_culled = 0;
        let Some(view) = view else { return };
        for bound in &frame.effects {
            let draws = !bound.is_empty();
            // A bound that isn't finite is never culled: it holds a size the renderer would draw without end.
            let seen = !draws || !bound.is_finite() || !view.excludes_box(bound.min, bound.max);
            self.stats.effects_tested += u32::from(draws);
            self.stats.effects_culled += u32::from(!seen);
            self.seen.push(seen);
        }
        if self.stats.effects_culled == 0 {
            return;
        }
        self.culled = true;
        let (kept, owners, seen) = (&mut self.kept, &frame.owners, self.seen.as_slice());
        kept.clear();
        let to = &mut kept.owners;
        keep(&frame.sprites, &owners.sprites, seen, (&mut kept.sprites, &mut to.sprites));
        keep(
            &frame.ribbon_points,
            &owners.ribbon_points,
            seen,
            (&mut kept.ribbon_points, &mut to.ribbon_points),
        );
        keep(&frame.meshes, &owners.meshes, seen, (&mut kept.meshes, &mut to.meshes));
        keep(
            &frame.mesh_particles,
            &owners.mesh_particles,
            seen,
            (&mut kept.mesh_particles, &mut to.mesh_particles),
        );
        keep(&frame.decals, &owners.decals, seen, (&mut kept.decals, &mut to.decals));
        keep(&frame.distortions, &owners.distortions, seen, (&mut kept.distortions, &mut to.distortions));
        keep(&frame.sprite_bends, &owners.sprite_bends, seen, (&mut kept.sprite_bends, &mut to.sprite_bends));
        keep(&frame.stateless, &owners.stateless, seen, (&mut kept.stateless, &mut to.stateless));
        // Kept instances still index the original emitter table. Keep the bounds whole so
        // the kept owners still name their effect's place in them (M6 N10).
        kept.effects.extend_from_slice(&frame.effects);
        kept.appended_from = frame.appended_from;
        kept.stats = frame.stats;
    }

    /// What this frame draws of `frame`: what the view test kept of it, or all of it.
    fn drawn<'a>(&'a self, frame: &'a VfxFrame) -> &'a VfxFrame {
        if self.culled { &self.kept } else { frame }
    }

    /// Which parts' pipelines are built, and whether a mask's is: what effects of another tier build before
    /// they take these ones' place (M4 T3). `None` while nothing is.
    pub(crate) fn held(&self) -> Option<VfxParts> {
        let sprites = self
            .gpu
            .as_ref()
            .filter(|gpu| gpu.pipelines.get(Which::Color, false).is_some())
            .map(|gpu| gpu.pipelines.get(Which::Mask, false).is_some());
        let built =
            |which, lookups| self.gpu.as_ref().is_some_and(|gpu| gpu.pipelines.get(which, lookups).is_some());
        let (sheets, banded) = (built(Which::SheetColor, false), built(Which::BandedColor, false));
        let strip_bands = built(Which::StripBandedColor, false);
        let lookups = built(Which::Color, true);
        let meshes = self.meshes.held();
        let decals = self.decals.held();
        let stamps = self.stamps.held();
        let distortion = self.distortions.held();
        let stateless = self.stateless.held();
        (sprites.is_some() || meshes.is_some() || decals || stamps || distortion || stateless.is_some()).then(
            || VfxParts {
                sprites: sprites.is_some(),
                meshes: meshes.is_some(),
                decals,
                stamps,
                distortion,
                mask: sprites.unwrap_or(false) || meshes.is_some_and(|(mask, _)| mask),
                sheets,
                banded,
                mesh_bands: meshes.is_some_and(|(_, banded)| banded),
                strip_bands,
                stateless: stateless.is_some(),
                stateless_sheets: stateless.unwrap_or(false),
                lookups,
            },
        )
    }

    /// A warm-up's step (`warm_up`): what [`Self::build`] would make and build of `parts`, where `on` says,
    /// for [`Self::adopt`]; and with `fog`, the fog's constants a load brings (M6 V17), what [`Self::set_fog`] would
    /// build again first. `None` when it's built.
    pub(crate) fn warm(
        &self,
        parts: VfxParts,
        fog: Option<&[(&'static str, f64)]>,
        on: BuildOn,
    ) -> Option<Step<WarmedVfx>> {
        let fog =
            fog.map_or_else(|| self.fog.clone(), |constants| late_constants(constants, self.takes_volumes));
        let maker = || VfxMaker { fog: fog.clone(), ..self.maker() };
        let sprites = self.warm_sprites(maker(), parts.sprites.then(|| parts.sprite_parts()), on);
        let mesh_parts = parts.meshes.then_some((parts.mask, parts.mesh_bands));
        let meshes = self.meshes.warm(maker(), &self.queue, mesh_parts, on);
        let decals = parts.decals.then(|| self.decals.warm(self.maker(), on)).flatten();
        let stamps = parts.stamps.then(|| self.stamps.warm(self.maker(), &self.queue, on)).flatten();
        let distortion =
            parts.distortion.then(|| self.distortions.warm(self.maker(), &self.queue, on)).flatten();
        let stateless_sheets = parts.stateless.then_some(parts.stateless_sheets);
        let stateless = self.stateless.warm(maker(), &self.queue, stateless_sheets, on);
        if sprites.is_none()
            && meshes.is_none()
            && decals.is_none()
            && stamps.is_none()
            && distortion.is_none()
            && stateless.is_none()
        {
            return None;
        }
        Some(Box::new(move |sources, cancel| WarmedVfx {
            fog,
            sprites: sprites.map(|step| step(sources, cancel)),
            meshes: meshes.map(|step| step(sources, cancel)),
            decals: decals.map(|step| step(sources, cancel)),
            stamps: stamps.map(|step| step(sources, cancel)),
            distortion: distortion.map(|step| step(sources, cancel)),
            stateless: stateless.map(|step| step(sources, cancel)),
        }))
    }

    /// The sprites' step: `parts`, where the load wants sprites, and those built so far again where `maker`'s fog
    /// constants are new to them.
    fn warm_sprites(
        &self,
        maker: VfxMaker,
        parts: Option<SpriteParts>,
        on: BuildOn,
    ) -> Option<Step<WarmedSprites>> {
        if let Some(gpu) = &self.gpu {
            let refog = gpu.builder.fog != maker.fog;
            if !refog && parts.is_none_or(|parts| gpu.pipelines.holds(parts)) {
                return None;
            }
            let builder = Builder { fog: maker.fog, ..gpu.builder.clone() };
            let mut pipelines = gpu.pipelines.clone();
            return Some(Box::new(move |_, _| {
                let mut wanted = if refog { pipelines.drop_colours() } else { Vec::new() };
                for pipeline in parts.into_iter().flat_map(SpriteParts::wanted) {
                    if !wanted.contains(&pipeline) {
                        wanted.push(pipeline);
                    }
                }
                pipelines.build_missing(&builder, wanted.into_iter(), on);
                WarmedSprites::Pipelines(pipelines)
            }));
        }
        let (parts, queue) = (parts?, self.queue.clone());
        Some(Box::new(move |sources, _| {
            let (builder, layouts) = maker.builder();
            let module = shaders::module(&maker.device, Program::Vfx, sources);
            let mut pipelines = SpritePipelines::new(module);
            pipelines.build_missing(&builder, parts.wanted(), on);
            WarmedSprites::Made(Box::new(VfxGpu::new(&maker, &queue, builder, pipelines, layouts)))
        }))
    }

    /// Takes in what a warm-up made or built, where it's still missing: its pipelines alone where the first effect
    /// made the rest meanwhile. Where its load brought fog constants (M6 V17), they replace those built without them,
    /// and what a frame built meanwhile is built again, where `on` says. One built with fewer than the frames have
    /// come to take is dropped: what's missing, the prewarm that follows builds.
    pub(crate) fn adopt(&mut self, mut warmed: WarmedVfx, on: BuildOn) {
        if !self.fog.iter().all(|constant| warmed.fog.contains(constant)) {
            (warmed.sprites, warmed.meshes, warmed.stateless) = (None, None, None);
        } else if warmed.fog != self.fog {
            // Each part's own, where it has one to build again.
            let sprites = self.gpu.as_ref().and_then(|_| warmed.sprites.take()).map(WarmedSprites::pipelines);
            let meshes = self.meshes.made().then(|| warmed.meshes.take()).flatten();
            let stateless = self.stateless.made().then(|| warmed.stateless.take()).flatten();
            let ahead =
                (sprites, meshes.map(WarmedMeshes::pipelines), stateless.map(WarmedStateless::pipelines));
            self.refog(warmed.fog, ahead, on);
        }
        match (warmed.sprites, &mut self.gpu) {
            (Some(WarmedSprites::Made(made)), None) => self.gpu = Some(made),
            (Some(warmed), Some(gpu)) => gpu.pipelines.adopt(warmed.pipelines()),
            _ => {}
        }
        if let Some(meshes) = warmed.meshes {
            self.meshes.adopt(meshes);
        }
        if let Some(decals) = warmed.decals {
            self.decals.adopt(decals);
        }
        if let Some(stamps) = warmed.stamps {
            self.stamps.adopt(stamps);
        }
        if let Some(distortion) = warmed.distortion {
            self.distortions.adopt(distortion);
        }
        if let Some(stateless) = warmed.stateless {
            self.stateless.adopt(stateless);
        }
        self.count_pipelines();
    }

    fn maker(&self) -> VfxMaker {
        VfxMaker {
            resources: self.resources.clone(),
            device: self.device.clone(),
            frame_layout: self.frame_layout.clone(),
            view_layout: self.view_layout.clone(),
            samples: self.samples,
            depth_format: self.depth_format,
            after_resolve: self.after_resolve,
            fog: self.fog.clone(),
            trenches: self.trenches,
            builds: self.builds.clone(),
        }
    }

    /// The CPU half of a frame: orders the frame's effects, back to front from `camera`, sizes their
    /// buffers and builds what they first need from `sources`: the sprites' part only for sprites or
    /// ribbons, the meshes' only for meshes, the decals' only for decals, the bends' only for bends on a tier with
    /// them. `exposure` is the frame's multiplier and whether the frame lights froxel fog's grid (M6 V14b: the sprites
    /// draw over it through the lookups variant, built for the first such frame), and `mask` whether post reads scene
    /// color's alpha. Empty, it costs this call alone.
    ///
    /// It draws what [`Self::test_view`] kept of `frame` this frame, and builds for the whole of it, so an effect
    /// the test culled finds its pipelines built as it comes into view, as it would have without the test.
    /// `stamps` are the frame's footprints (M6 V7), which aren't effects: drawn whole, with their part built for
    /// the first.
    #[allow(clippy::too_many_arguments, reason = "the frame's two lists beside what draws them")]
    pub(crate) fn prepare(
        &mut self,
        frame: &VfxFrame,
        stamps: (&[VfxStamp], bool),
        camera: Option<&CameraData>,
        (exposure, over_grid): (f32, bool),
        mask: bool,
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        profiling::scope!("Vfx::prepare");
        let kept = std::mem::take(&mut self.kept);
        let drawn = if self.culled { &kept } else { frame };
        let over_grid = over_grid && self.after_resolve;
        self.prepare_drawn(frame, drawn, camera, (exposure, mask, over_grid), sources, on);
        self.kept = kept;
        self.prepare_stamps(stamps, camera.is_some(), sources, on);
    }

    /// The stamps' share of [`Self::prepare`]: their part built for the first, and packed, unless there's no view;
    /// with the cover's shade where `stamps.1` (the renderer draws the weather's cover).
    fn prepare_stamps(
        &mut self,
        stamps: (&[VfxStamp], bool),
        view: bool,
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        let (stamps, cover) = stamps;
        self.stamps.clear();
        self.stats.stamps = 0;
        self.stats.stamp_atlas_bytes = self.stamps.atlas_bytes();
        if stamps.is_empty() || !view {
            return;
        }
        if !self.stamps.held() {
            self.build(sources, VfxParts { stamps: true, ..VfxParts::default() }, on);
            self.stats.stamp_atlas_bytes = self.stamps.atlas_bytes();
        }
        self.stamps.prepare((stamps, cover), &self.device, &self.queue);
        self.stats.stamps = self.stamps.count();
        self.stats.rejected += self.stamps.rejected;
        self.stats.bytes += self.stamps.bytes();
    }

    /// [`Self::prepare`], building for `frame` and drawing `drawn`.
    fn prepare_drawn(
        &mut self,
        frame: &VfxFrame,
        drawn: &VfxFrame,
        camera: Option<&CameraData>,
        (exposure, mask, over_grid): (f32, bool, bool),
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        self.over_grid = false;
        self.sprites.clear();
        self.points.clear();
        self.sprite_worlds.clear();
        self.points_from = 0;
        self.order.clear();
        self.sprite_depths.clear();
        self.steps.clear();
        self.plan.draws.clear();
        self.meshes.clear();
        self.decals.clear();
        self.distortions.clear();
        self.stats.sprites = 0;
        self.stats.ribbon_points = 0;
        self.stats.meshes = 0;
        self.stats.mesh_particles = 0;
        self.stats.mesh_runs = 0;
        self.stats.decals = 0;
        self.stats.distortions = 0;
        self.stats.sprite_bends = 0;
        self.stats.rejected = 0;
        self.stats.bytes = 0;
        self.stats.color_draws = 0;
        self.stats.textured_sprites = 0;
        self.stats.sheets_as_shapes = 0;
        self.stats.banded_sprites = 0;
        self.stats.banded_strips = 0;
        self.stats.pixels = 0;
        self.stats.world_pixels = 0;
        self.stats.mesh_particle_pixels = 0;
        self.stats.stateless_pixels = 0;
        self.stats.stateless_written = frame.stateless.len() as u32;
        self.stats.stateless_culled = frame.stateless.len().saturating_sub(drawn.stateless.len()) as u32;
        self.stats.stateless_instances = 0;
        self.stats.stateless_left_out = 0;
        self.stats.stateless_particles = 0;
        self.stats.stateless_particles_left_out = 0;
        self.stats.stateless_draws = 0;
        self.stats.stateless_bytes = 0;
        self.stateless.clear();
        self.frame_atlas = None;
        self.screen_share = [0.0; 2];
        self.mesh_particle_share = 0.0;
        self.stats.simulation = frame.stats;
        let Some(camera) = camera.filter(|_| !frame.is_empty()) else {
            if let Some(gpu) = &mut self.gpu {
                gpu.depth_groups = CachedBindGroup::default();
                gpu.sheet_depth_groups = CachedBindGroup::default();
            }
            self.meshes.forget_depth();
            self.distortions.forget_depth();
            self.stateless.forget_depth();
            return;
        };
        let bends = self.distortions.resolution().any();
        let atlases = &self.atlases;
        let referenced = frame
            .stateless
            .iter()
            .filter_map(|instance| frame.stateless_emitters.get(instance.emitter() as usize));
        let sheets = VfxStateless::frame_atlas(referenced, atlases).is_some();
        let parts_of = |frame: &VfxFrame| VfxParts {
            sprites: !(frame.sprites.is_empty() && frame.ribbon_points.is_empty()),
            meshes: !(frame.meshes.is_empty() && frame.mesh_particles.is_empty()),
            decals: !frame.decals.is_empty(),
            stamps: false,
            distortion: !(frame.distortions.is_empty() && frame.sprite_bends.is_empty()) && bends,
            mask,
            sheets: frame_atlas(&frame.sprites, atlases).is_some(),
            banded: frame.sprites.iter().any(|sprite| sprite.light == VfxLight::Banded),
            mesh_bands: frame.mesh_particles.iter().any(|particle| particle.banded),
            strip_bands: frame.ribbon_points.iter().any(|point| point.banded),
            stateless: !frame.stateless.is_empty(),
            stateless_sheets: !frame.stateless.is_empty() && sheets,
            lookups: over_grid,
        };
        let (built, parts) = (parts_of(frame), parts_of(drawn));
        self.frame_atlas = frame_atlas(&drawn.sprites, &self.atlases);
        // A frame with nothing painted keeps no view of the prepass's depth in the textured variant's groups.
        if self.frame_atlas.is_none()
            && let Some(gpu) = &mut self.gpu
        {
            gpu.sheet_depth_groups = CachedBindGroup::default();
        }
        self.build(sources, built, on);
        self.over_grid = over_grid;
        self.emissive = 1.0 / exposure.max(1e-6);
        self.mask_read = mask;
        if parts.sprites {
            self.prepare_sprites(drawn, camera);
        } else if let Some(gpu) = &mut self.gpu {
            gpu.depth_groups = CachedBindGroup::default();
            gpu.sheet_depth_groups = CachedBindGroup::default();
        }
        if parts.meshes {
            let meshes = (drawn.meshes.as_slice(), drawn.mesh_particles.as_slice());
            self.meshes.prepare(meshes, camera, &self.device, &self.queue);
            self.stats.meshes = self.meshes.count();
            self.stats.mesh_particles = self.meshes.particles;
            self.mesh_particle_share = pixels::mesh_particle_share(&drawn.mesh_particles, camera);
            self.stats.rejected += self.meshes.rejected;
            self.stats.bytes += self.meshes.bytes();
        } else {
            self.meshes.forget_depth();
        }
        if parts.decals {
            self.decals.prepare(&drawn.decals, &self.device, &self.queue);
            self.stats.decals = self.decals.count();
            self.stats.rejected += self.decals.rejected;
            self.stats.bytes += self.decals.bytes();
        }
        if parts.distortion {
            let bends = (drawn.distortions.as_slice(), drawn.sprite_bends.as_slice());
            self.distortions.prepare(bends, camera, &self.device, &self.queue);
            self.stats.distortions = self.distortions.count();
            self.stats.sprite_bends = self.distortions.sprite_count();
            self.stats.rejected += self.distortions.rejected;
            self.stats.bytes += self.distortions.bytes();
        } else {
            self.distortions.forget_depth();
        }
        if parts.stateless {
            let (emitters, instances) = (&frame.stateless_emitters, &drawn.stateless);
            let cap = self.stateless_cap;
            // Where the world's own instances start, after combat's (after M6 Z3's review): combat's take the cap
            // first.
            let appended = drawn.appended_from.map_or(instances.len(), |from| {
                drawn.owners.stateless.iter().position(|&owner| owner >= from).unwrap_or(instances.len())
            });
            self.stateless.prepare(
                emitters,
                (instances, appended as u32),
                camera,
                cap,
                &self.atlases,
                &self.device,
                &self.queue,
            );
            let counts = self.stateless.counts();
            self.stats.stateless_instances = counts.instances;
            self.stats.stateless_left_out = counts.left_out;
            self.stats.stateless_particles = counts.particles;
            self.stats.stateless_particles_left_out = counts.particles_left_out;
            self.stats.stateless_bytes = counts.bytes;
            self.stats.rejected += counts.rejected;
            self.stats.bytes += counts.bytes;
        } else {
            self.stateless.forget_depth();
        }
        self.sprite_depths.extend(self.order.iter().take(self.sprites.len()).map(|&(depth, _)| depth));
        let meshes = (self.meshes.depths(), self.meshes.joins());
        mesh::plan_steps(&self.plan.draws, &self.sprite_depths, meshes, &mut self.steps);
        self.stats.color_draws = self.steps.len() as u32;
        self.stats.mesh_runs = self.meshes.particle_runs(&self.steps);
    }

    /// The sprites' and ribbons' share of [`Self::prepare`], once their part is built.
    fn prepare_sprites(&mut self, frame: &VfxFrame, camera: &CameraData) {
        let gpu = self.gpu.as_mut().expect("built for sprites");
        // Whatever would pass a buffer's limit doesn't draw (review RA-004): the simulation's caps
        // are far below it.
        let sprite_size = size_of::<GpuVfxSprite>() as u64;
        let point_size = size_of::<GpuVfxRibbonPoint>() as u64;
        let max_sprites = gpu.sprites.max_items(sprite_size) as usize;
        let max_points = gpu.ribbon.max_items(point_size) as usize;
        let sprites = &frame.sprites[..frame.sprites.len().min(max_sprites)];
        self.order.extend(
            sprites
                .iter()
                .enumerate()
                .filter(|(_, sprite)| sprite.position.is_finite())
                .map(|(index, sprite)| (camera.view_depth(sprite.position), index as u32)),
        );
        // Ties keep the frame's order; unstable, so sorting never allocates.
        self.order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let (atlases, frame_atlas) = (&self.atlases, self.frame_atlas);
        let atlas = frame_atlas.and_then(|id| atlases.get(id));
        let (mut textured, mut as_shapes, mut banded) = (0, 0, 0);
        // The appended world's things are those its bounds own (M6 N10); a list without owners is the first world's.
        let world_from = frame.appended_from.map(usize::from);
        let of_world = |owners: &[u16], len: usize, index: usize| {
            world_from
                .zip(VfxOwners::of(owners, len))
                .is_some_and(|(from, owners)| usize::from(owners[index]) >= from)
        };
        let worlds = &mut self.sprite_worlds;
        self.sprites.extend(self.order.iter().filter_map(|&(_, index)| {
            let sprite = &sprites[index as usize];
            let (packed, painted) = GpuVfxSprite::new(sprite)?.painted(sprite.sheet, atlas);
            textured += u32::from(painted);
            banded += u32::from(sprite.light == VfxLight::Banded);
            let elsewhere = sprite.sheet.is_some_and(|frame| {
                Some(frame.atlas) != frame_atlas
                    && atlases.get(frame.atlas).is_some_and(|a| a.holds(frame.layer))
            });
            as_shapes += u32::from(elsewhere);
            worlds.push(of_world(&frame.owners.sprites, frame.sprites.len(), index as usize));
            Some(packed)
        }));
        self.stats.textured_sprites = textured;
        self.stats.sheets_as_shapes = as_shapes;
        self.stats.banded_sprites = banded;
        if as_shapes > 0 && !self.told_sheets_as_shapes {
            self.told_sheets_as_shapes = true;
            tracing::debug!(
                target: crate::LOG_TARGET,
                sprites = as_shapes,
                "painted sprites of a second effects atlas drew as their shapes: a frame binds one atlas"
            );
        }
        let points = &frame.ribbon_points[..frame.ribbon_points.len().min(max_points)];
        // The worlds' ribbons apart, the appended one's after: a world writes its points after another's.
        let split = (0..points.len())
            .find(|&index| of_world(&frame.owners.ribbon_points, frame.ribbon_points.len(), index))
            .unwrap_or(points.len());
        pack_ribbon_points(&points[..split], camera.position, &mut self.points);
        self.points_from = self.points.len();
        pack_ribbon_points(&points[split..], camera.position, &mut self.points);
        self.stats.banded_strips = banded_strips(&self.points);
        plan_color_draws(&self.sprites, &self.order, &self.points, camera, &mut self.plan);
        self.screen_share = pixels::screen_share(
            &self.sprites,
            &self.points,
            camera,
            (&self.sprite_worlds, self.points_from),
        );
        self.stats.sprites = self.sprites.len() as u32;
        self.stats.ribbon_points = self.points.len() as u32;
        let total = frame.sprites.len() + frame.ribbon_points.len();
        self.stats.rejected = (total - self.sprites.len() - self.points.len()) as u32;
        let (sprite_bytes, point_bytes) =
            (self.sprites.len() as u64 * sprite_size, self.points.len() as u64 * point_size);
        self.stats.bytes = sprite_bytes + point_bytes;
        let grew = gpu.sprites.reserve(&self.device, &self.queue, sprite_bytes, 0)
            | gpu.ribbon.reserve(&self.device, &self.queue, point_bytes, 0);
        if grew {
            gpu.buffers_group = buffers_group(
                &self.device,
                &gpu.buffers_layout,
                gpu.sprites.buffer(),
                gpu.ribbon.buffer(),
                &gpu.uniforms,
                &gpu.sampler,
            );
            gpu.lookups_group = None;
        }
    }

    /// The frame's uploads and draws, for [`Renderer::record`](crate::Renderer::record): `None` when
    /// it has no effects. `output` is the target's size, and `post_input` the size of what post reads, which
    /// the bends' offsets are a share of; `grid` froxel fog's gathered texture on a frame that lights it (M6 V14b).
    pub(crate) fn split_for_record(
        &mut self,
        output: (u32, u32),
        post_input: (u32, u32),
        grid: Option<&wgpu::TextureView>,
    ) -> Option<(VfxUpload<'_>, VfxDraw<'_>)> {
        // Sprites, meshes and ribbons draw at output size after the resolve, else at scene size,
        // which is what post reads there.
        let (width, height) = if self.after_resolve { output } else { post_input };
        let to_pixels = |share: f64| (share * f64::from(width) * f64::from(height)).round() as u64;
        let [pixels, world_pixels] = self.screen_share.map(to_pixels);
        // The particles that aren't sprites (M6 Z3) draw in the same pass as the sprites, at the same size.
        let (mesh_particle_pixels, stateless_pixels) =
            (to_pixels(self.mesh_particle_share), to_pixels(self.stateless.share()));
        let instances = (self.sprites.len() + self.points.len()) as u32;
        // A frame with a painted sprite draws through the textured variant, with its atlas, once it's built.
        let atlas = self
            .frame_atlas
            .filter(|_| self.stats.textured_sprites > 0)
            .and_then(|id| self.atlases.get(id))
            .map(|atlas| &atlas.view);
        let device = &self.device;
        let (banded, strips) = (self.stats.banded_sprites > 0, self.stats.banded_strips > 0);
        let grid = grid.filter(|_| self.over_grid);
        let sprites = self.gpu.as_mut().filter(|_| instances > 0).and_then(|gpu| {
            if let Some(grid) = grid
                && gpu.lookups_group.as_ref().is_none_or(|(held, _)| held != grid)
            {
                let group = lookups_group(
                    device,
                    &gpu.buffers_lookups_layout,
                    (gpu.sprites.buffer(), gpu.ribbon.buffer(), &gpu.uniforms),
                    (&gpu.sampler, grid),
                );
                gpu.lookups_group = Some((grid.clone(), group));
            }
            let built = &gpu.pipelines;
            let sheets = atlas.filter(|_| built.get(Which::SheetColor, false).is_some());
            // A frame with a banded strip draws through the banded variant's ribbon path, and one with a banded sprite
            // through the banded variant, once it's built; a pipeline without bands draws a banded sprite lit, and one
            // without the ribbon path a banded strip emissive.
            let chosen = |[strip_banded, banded_color, color]: [Which; 3]| {
                [(strip_banded, strips), (banded_color, banded), (color, true)]
                    .into_iter()
                    .find(|&(which, wanted)| wanted && built.get(which, false).is_some())
                    .map(|(which, _)| which)
            };
            let (which, mask) = match sheets {
                Some(_) => (
                    chosen([Which::SheetStripBandedColor, Which::SheetBandedColor, Which::SheetColor])?,
                    built.get(Which::SheetMask, false),
                ),
                None => (
                    chosen([Which::StripBandedColor, Which::BandedColor, Which::Color])?,
                    built.get(Which::Mask, false),
                ),
            };
            let color = built.get(which, false)?;
            // Over froxel fog's grid, after the resolve, through the chosen pipeline's twin once it's built (M6 V14b).
            let over = grid.and(built.get(which, true)).zip(gpu.lookups_group.as_ref());
            let (after_color, after_buffers) = match over {
                Some((pipeline, (_, group))) => (pipeline, group),
                None => (color, &gpu.buffers_group),
            };
            let uniforms = GpuVfxUniforms {
                target_size: [
                    output.0 as f32,
                    output.1 as f32,
                    1.0 / output.0.max(1) as f32,
                    1.0 / output.1.max(1) as f32,
                ],
                sprite_count: self.sprites.len() as u32,
                emissive: self.emissive,
                padding: [0.0; 2],
            };
            let upload = SpriteUpload {
                uniforms,
                uniforms_buffer: &gpu.uniforms,
                sprites: &self.sprites,
                sprites_buffer: gpu.sprites.buffer(),
                points: &self.points,
                points_buffer: gpu.ribbon.buffer(),
            };
            let textures = match sheets {
                Some(atlas) => gpu.sheet_main_groups.get(
                    device,
                    Some("vfx sheet textures"),
                    &gpu.sheet_textures_layout,
                    &[&gpu.map, &gpu.stand_in, atlas],
                ),
                None => &gpu.main_group,
            };
            let main = SpriteMain {
                color: (!self.after_resolve).then_some(color),
                mask: mask.filter(|_| self.mask_read),
                buffers: &gpu.buffers_group,
                textures,
                instances,
            };
            let after = self.after_resolve.then_some(match sheets {
                Some(atlas) => SpriteAfter {
                    color: after_color,
                    buffers: after_buffers,
                    textures_layout: &gpu.sheet_textures_layout,
                    map: &gpu.map,
                    atlas: Some(atlas),
                    depth_groups: &mut gpu.sheet_depth_groups,
                },
                None => SpriteAfter {
                    color: after_color,
                    buffers: after_buffers,
                    textures_layout: &gpu.textures_layout,
                    map: &gpu.map,
                    atlas: None,
                    depth_groups: &mut gpu.depth_groups,
                },
            });
            Some((upload, main, after))
        });
        // Counted only where they draw: a frame whose colour pipeline isn't built yet shades none.
        self.stats.pixels = if sprites.is_some() { pixels } else { 0 };
        self.stats.world_pixels = if sprites.is_some() { world_pixels } else { 0 };
        let meshes =
            self.meshes.split_for_record((width, height), self.emissive, self.after_resolve, self.mask_read);
        let decals = self.decals.split_for_record(self.emissive);
        let stamps = self.stamps.split_for_record();
        let distortion = self.distortions.split_for_record(post_input);
        let stateless =
            self.stateless.split_for_record(output, self.emissive, self.after_resolve, &self.atlases);
        self.stats.stateless_draws = u32::from(stateless.is_some());
        // Counted only where they draw, as the sprites' are.
        self.stats.mesh_particle_pixels = if meshes.is_some() { mesh_particle_pixels } else { 0 };
        self.stats.stateless_pixels = if stateless.is_some() { stateless_pixels } else { 0 };
        if sprites.is_none()
            && meshes.is_none()
            && decals.is_none()
            && stamps.is_none()
            && distortion.is_none()
            && stateless.is_none()
        {
            return None;
        }
        let (sprite_upload, sprite_main, sprite_after) = match sprites {
            Some((upload, main, after)) => (Some(upload), Some(main), after),
            None => (None, None, None),
        };
        let (mesh_upload, mesh_draws) = meshes.unzip();
        let (mesh_main, mesh_after) = match mesh_draws {
            Some(MeshDraws { main, after }) => (Some(main), after),
            None => (None, None),
        };
        let (decal_upload, decals) = decals.unzip();
        let (stamp_upload, stamps) = stamps.unzip();
        let (distortion_upload, distortion) = distortion.unzip();
        let (stateless_upload, stateless_draws) = stateless.unzip();
        let (stateless_main, stateless_after) = match stateless_draws {
            Some(StatelessDraws { main, after }) => (main, after),
            None => (None, None),
        };
        let upload = VfxUpload {
            sprites: sprite_upload,
            meshes: mesh_upload,
            decals: decal_upload,
            stamps: stamp_upload,
            distortion: distortion_upload,
            stateless: stateless_upload,
        };
        let main = VfxMainDraw {
            sprites: sprite_main,
            meshes: mesh_main,
            steps: &self.steps,
            stateless: stateless_main,
        };
        // Decals alone add no pass after the resolve: they're the main pass's. Stateless particles do (M6 N8b).
        let draws_after = sprite_after.is_some() || mesh_after.is_some() || stateless_after.is_some();
        let after = (self.after_resolve && draws_after).then_some(VfxAfterResolve {
            device: &self.device,
            sprites: sprite_after,
            meshes: mesh_after,
            steps: &self.steps,
            stateless: stateless_after,
        });
        Some((upload, VfxDraw { main, after, decals, stamps, distortion }))
    }

    /// The pipelines built so far, to build anew from new sources (`shader_builds`): the sprites' if
    /// `sprites` changed, the meshes' if `meshes` did, the decals' and the stamps' (their program's) if `decals`
    /// did, the bends' if `distortion` did. `None` until the first effect: nothing to build.
    pub(crate) fn rebuild(
        &self,
        sprites: bool,
        meshes: bool,
        decals: bool,
        distortion: bool,
        stateless: bool,
    ) -> Option<Step<VfxPipelines>> {
        let sprites = self.gpu.as_ref().filter(|_| sprites).map(|gpu| {
            let (builder, built) = (gpu.builder.clone(), gpu.pipelines.built());
            move |sources: &ShaderSources| {
                let module = shaders::module(&builder.device, Program::Vfx, sources);
                let mut pipelines = SpritePipelines::new(module);
                for (which, lookups) in built {
                    let pipeline = builder.build(&pipelines.module, which, lookups);
                    *pipelines.slot(which, lookups) = Some(pipeline);
                }
                pipelines
            }
        });
        let meshes = meshes.then(|| self.meshes.rebuild()).flatten();
        let stamps = decals.then(|| self.stamps.rebuild()).flatten();
        let decals = decals.then(|| self.decals.rebuild()).flatten();
        let distortion = distortion.then(|| self.distortions.rebuild()).flatten();
        let stateless = stateless.then(|| self.stateless.rebuild()).flatten();
        if sprites.is_none()
            && meshes.is_none()
            && decals.is_none()
            && stamps.is_none()
            && distortion.is_none()
            && stateless.is_none()
        {
            return None;
        }
        Some(Box::new(move |sources, cancel| VfxPipelines {
            sprites: sprites.map(|build| build(sources)),
            meshes: meshes.map(|step| step(sources, cancel)),
            decals: decals.map(|step| step(sources, cancel)),
            stamps: stamps.map(|step| step(sources, cancel)),
            distortion: distortion.map(|step| step(sources, cancel)),
            stateless: stateless.map(|step| step(sources, cancel)),
        }))
    }

    /// How many pipelines it has built, which a build off the frame thread checks it rebuilt.
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.stats.pipelines
    }

    /// Swaps in what [`Self::rebuild`] built, keeping what it didn't.
    pub(crate) fn set_pipelines(&mut self, pipelines: VfxPipelines) {
        if let (Some(gpu), Some(sprites)) = (self.gpu.as_mut(), pipelines.sprites) {
            gpu.pipelines = sprites;
        }
        if let Some(meshes) = pipelines.meshes {
            self.meshes.set_pipelines(meshes);
        }
        if let Some(decals) = pipelines.decals {
            self.decals.set_pipelines(decals);
        }
        if let Some(stamps) = pipelines.stamps {
            self.stamps.set_pipelines(stamps);
        }
        if let Some(distortion) = pipelines.distortion {
            self.distortions.set_pipelines(distortion);
        }
        if let Some(stateless) = pipelines.stateless {
            self.stateless.set_pipelines(stateless);
        }
        self.count_pipelines();
    }

    pub(crate) fn stats(&self) -> VfxRenderStats {
        self.stats
    }

    /// Uploads a library's sheets as its effects atlas (M6 N4b, the `atlas` module).
    pub(crate) fn load_atlas(
        &mut self,
        gpu: &sapphire_rhi::GpuContext,
        sheets: &[&sapphire_assets::effect_sheet::ArchivedEffectSheet],
        top: sapphire_assets::texture::AtlasTop,
    ) -> Result<atlas::EffectAtlas, atlas::EffectAtlasError> {
        let loaded = self.atlases.load(gpu, sheets, top)?;
        self.count_atlases();
        Ok(loaded)
    }

    /// Lets the atlas `id` go, and the groups that held it, saying whether it was held: a sprite naming it shows
    /// its shape from then on.
    pub(crate) fn release_atlas(&mut self, id: VfxAtlasId) -> bool {
        let released = self.atlases.release(id);
        if released && let Some(gpu) = &mut self.gpu {
            gpu.sheet_main_groups = CachedBindGroup::default();
            gpu.sheet_depth_groups = CachedBindGroup::default();
        }
        if released {
            self.stateless.forget_atlas();
        }
        if self.frame_atlas == Some(id) {
            self.frame_atlas = None;
            self.stats.textured_sprites = 0;
        }
        self.count_atlases();
        released
    }

    /// Takes over `old`'s atlases, a tier change's (M4 T3): an atlas is a library's, not a tier's, so it keeps the
    /// levels it was loaded with until its library loads again.
    pub(crate) fn take_atlases(&mut self, old: &mut Self) {
        self.atlases = std::mem::take(&mut old.atlases);
        self.count_atlases();
    }

    fn count_atlases(&mut self) {
        (self.stats.atlas_bytes, self.stats.atlas_layers) = self.atlases.resident();
    }

    /// Whether an effects atlas is resident (M6 N4b): what [`Renderer::prewarm_vfx`](crate::Renderer::prewarm_vfx)
    /// builds the textured pair for.
    pub(crate) fn has_atlases(&self) -> bool {
        self.atlases.resident().1 > 0
    }
}

/// The atlas a frame of `sprites` draws its painted ones through (M6 N4b): the first by name of those they name that
/// `atlases` holds with their layer, or none, so a frame with nothing painted takes the plain pipelines. Its other
/// atlases' sprites show their shapes.
fn frame_atlas(sprites: &[VfxSprite], atlases: &Atlases) -> Option<VfxAtlasId> {
    sprites
        .iter()
        .filter_map(|sprite| sprite.sheet)
        .filter(|frame| atlases.get(frame.atlas).is_some_and(|atlas| atlas.holds(frame.layer)))
        .map(|frame| frame.atlas)
        .min()
}

/// The frame's effects' uploads.
#[derive(Debug)]
pub(crate) struct VfxUpload<'a> {
    sprites: Option<SpriteUpload<'a>>,
    meshes: Option<MeshUpload<'a>>,
    decals: Option<DecalUpload<'a>>,
    stamps: Option<StampUpload<'a>>,
    distortion: Option<DistortionUpload<'a>>,
    stateless: Option<StatelessUpload<'a>>,
}

/// The sprites' and ribbons' uploads.
#[derive(Debug)]
struct SpriteUpload<'a> {
    uniforms: GpuVfxUniforms,
    uniforms_buffer: &'a wgpu::Buffer,
    sprites: &'a [GpuVfxSprite],
    sprites_buffer: &'a wgpu::Buffer,
    points: &'a [GpuVfxRibbonPoint],
    points_buffer: &'a wgpu::Buffer,
}

impl VfxUpload<'_> {
    pub(crate) fn write(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        if let Some(sprites) = &self.sprites {
            buffer::stage(belt, encoder, sprites.uniforms_buffer, 0, bytemuck::bytes_of(&sprites.uniforms));
            buffer::stage(belt, encoder, sprites.sprites_buffer, 0, bytemuck::cast_slice(sprites.sprites));
            buffer::stage(belt, encoder, sprites.points_buffer, 0, bytemuck::cast_slice(sprites.points));
        }
        if let Some(meshes) = &self.meshes {
            meshes.write(belt, encoder);
        }
        if let Some(decals) = &self.decals {
            decals.write(belt, encoder);
        }
        if let Some(stamps) = &self.stamps {
            stamps.write(belt, encoder);
        }
        if let Some(distortion) = &self.distortion {
            distortion.write(belt, encoder);
        }
        if let Some(stateless) = &self.stateless {
            stateless.write(belt, encoder);
        }
    }
}

/// The frame's effects' draws.
#[derive(Debug)]
pub(crate) struct VfxDraw<'a> {
    /// What ends the main pass.
    pub main: VfxMainDraw<'a>,
    /// What draws over temporal AA's resolve, in [`PASS`]: `None` without temporal AA, or with decals alone.
    pub after: Option<VfxAfterResolve<'a>>,
    /// The ground decals (M5 L7), which draw inside the main pass after its opaque surfaces (the `decal`
    /// module's docs).
    pub decals: Option<DecalDraw<'a>>,
    /// The footprints' stamps (M6 V7), which draw in the main pass with the decals, before them (the `stamp`
    /// module's docs).
    pub stamps: Option<StampDraw<'a>>,
    /// The bends (M5 L6), drawn into their offsets in [`distortion::PASS`] before post's composite reads them:
    /// `None` without a bend, or on a tier without them.
    pub distortion: Option<DistortionDraw<'a>>,
}

/// What draws sprites and ribbons in a pass: groups 2 and 3.
#[derive(Clone, Copy, Debug)]
struct SpriteBind<'a> {
    buffers: &'a wgpu::BindGroup,
    textures: &'a wgpu::BindGroup,
}

impl SpriteBind<'_> {
    fn bind(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(2, self.buffers, &[]);
        pass.set_bind_group(3, self.textures, &[]);
    }
}

/// What a colour draw has bound: sprites', or meshes' (banded or not, M6 N7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bound {
    Sprites,
    Meshes { banded: bool },
}

/// Draws the color `steps` in order, binding sprites' or meshes' pipeline and groups only when the kind of
/// step changes, so a frame of sprites alone draws as it always has. A run of banded mesh particles binds the
/// meshes' banded variant (M6 N7).
fn draw_steps(
    pass: &mut wgpu::RenderPass<'_>,
    steps: &[ColorStep],
    sprites: Option<(&wgpu::RenderPipeline, SpriteBind<'_>)>,
    meshes: Option<(mesh::MeshColor<'_>, MeshBind<'_>)>,
) -> PassCounts {
    let mut counts = PassCounts::default();
    let mut bound = None;
    for step in steps {
        match step {
            ColorStep::Instances(range) => {
                let Some((pipeline, bind)) = sprites else { continue };
                if bound != Some(Bound::Sprites) {
                    bind.bind(pass, pipeline);
                    bound = Some(Bound::Sprites);
                }
                pass.draw(0..4, range.clone());
                counts = counts.plus(&PassCounts::call(range.len() as u32, 2));
            }
            ColorStep::Meshes(run) => {
                let Some((color, bind)) = &meshes else { continue };
                let (pipeline, banded) = color.for_run(bind, run.start);
                if bound != Some(Bound::Meshes { banded }) {
                    bind.bind(pass, pipeline);
                    bound = Some(Bound::Meshes { banded });
                }
                counts = counts.plus(&bind.draw(pass, run.clone()));
            }
        }
    }
    counts
}

/// What ends the main pass of the sprites.
#[derive(Clone, Copy, Debug)]
struct SpriteMain<'a> {
    color: Option<&'a wgpu::RenderPipeline>,
    mask: Option<&'a wgpu::RenderPipeline>,
    buffers: &'a wgpu::BindGroup,
    textures: &'a wgpu::BindGroup,
    instances: u32,
}

/// What ends the main pass: the masks, where post reads them, and the color without temporal AA.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VfxMainDraw<'a> {
    sprites: Option<SpriteMain<'a>>,
    meshes: Option<mesh::MeshMain<'a>>,
    /// The color draw's steps.
    steps: &'a [ColorStep],
    /// The stateless particles (M6 N8b), after the rest.
    stateless: Option<StatelessMain<'a>>,
}

impl VfxMainDraw<'_> {
    /// Binds `frame`, the world's frame group, as group 0; group 1 stays as the main pass bound it.
    /// What it drew, a quad of two triangles an instance.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) -> PassCounts {
        let mut counts = PassCounts::default();
        if self.sprites.is_none() && self.meshes.is_none() && self.stateless.is_none() {
            // A frame of decals alone: they drew earlier in the pass, and counted there.
            return counts;
        }
        pass.set_bind_group(0, frame, &[]);
        let sprite_bind =
            self.sprites.map(|sprites| SpriteBind { buffers: sprites.buffers, textures: sprites.textures });
        if let (Some(sprites), Some(bind)) = (self.sprites, sprite_bind)
            && let Some(mask) = sprites.mask
        {
            bind.bind(pass, mask);
            pass.draw(0..4, 0..sprites.instances);
            counts = counts.plus(&PassCounts::call(sprites.instances, 2));
        }
        if let Some(meshes) = self.meshes
            && let Some(mask) = meshes.mask
        {
            counts = counts.plus(&meshes.bind.draw_all(pass, mask));
        }
        let sprites = self.sprites.and_then(|sprites| sprites.color).zip(sprite_bind);
        let meshes = self.meshes.and_then(|meshes| meshes.color.map(|color| (color, meshes.bind)));
        if sprites.is_some() || meshes.is_some() {
            counts = counts.plus(&draw_steps(pass, self.steps, sprites, meshes));
        }
        if let Some(stateless) = &self.stateless {
            counts = counts.plus(&stateless.draw(pass));
        }
        counts
    }
}

/// What draws the sprites over temporal AA's resolve: with an atlas, the textured variant (M6 N4b).
#[derive(Debug)]
struct SpriteAfter<'a> {
    color: &'a wgpu::RenderPipeline,
    buffers: &'a wgpu::BindGroup,
    textures_layout: &'a wgpu::BindGroupLayout,
    map: &'a wgpu::TextureView,
    atlas: Option<&'a wgpu::TextureView>,
    depth_groups: &'a mut CachedBindGroup<3>,
}

/// What draws over temporal AA's resolve.
#[derive(Debug)]
pub(crate) struct VfxAfterResolve<'a> {
    device: &'a wgpu::Device,
    sprites: Option<SpriteAfter<'a>>,
    meshes: Option<mesh::MeshAfter<'a>>,
    /// The color draw's steps.
    steps: &'a [ColorStep],
    /// The stateless particles (M6 N8b), after the rest.
    stateless: Option<StatelessAfter<'a>>,
}

/// The pass's textures.
///
/// **Drawing after the resolve (M6 F6), for whatever else joins the effects there** (W6's
/// precipitation, N4b's and N8b's particles): the renderer's `draws_after_resolve` is the one
/// predicate that says a frame draws here, and the resolve writes its display frame only on a
/// frame it holds, so a new kind of draw extends it rather than testing anything of its own;
/// otherwise a frame with that draw and no effects would have no `frame` but the history, which
/// must never hold what draws here. Each such pass loads `frame`, draws over it after the effects,
/// reads the scene prepass's `depth`, and copies nothing: the measurement arm's copy is a pass of its
/// own (`COPY_PASS`), made whenever the predicate holds, so `frame` is filled in both arms whatever
/// draws. `frame` is a render attachment while it's drawn into: no pass here samples it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AfterResolveTargets {
    /// Where the effects draw, loading what it holds, which post reads next: temporal AA's display
    /// frame, or depth of field's composite, neither of which any pass reads after (M6 F6); with the
    /// measurement arm's separate outputs, `COPY_PASS`'s copy of either, as before F6.
    pub frame: TextureId,
    /// The scene prepass's depth.
    pub depth: TextureId,
}

impl VfxAfterResolve<'_> {
    /// Makes the groups it draws with from the scene prepass's `depth`, before the pass it draws in begins (the
    /// renderer's `after_resolve`): what then draws over temporal AA's frame.
    pub(crate) fn bind(&mut self, depth: &wgpu::TextureView, labels: bool) -> VfxAfterBound<'_> {
        let label = labels.then_some("vfx");
        let device = self.device;
        let sprites = self.sprites.as_mut().map(|sprites| {
            let (with, without) =
                ([sprites.map, depth, sprites.atlas.unwrap_or(depth)], [sprites.map, depth]);
            let views: &[&wgpu::TextureView] = if sprites.atlas.is_some() { &with } else { &without };
            let textures = sprites.depth_groups.get(device, label, sprites.textures_layout, views);
            (sprites.color, SpriteBind { buffers: sprites.buffers, textures })
        });
        let meshes = self.meshes.as_mut().map(|meshes| (meshes.color, meshes.bind(device, label, depth)));
        let stateless = self.stateless.as_mut().map(|stateless| stateless.bind(device, label, depth));
        VfxAfterBound { steps: self.steps, sprites, meshes, stateless }
    }
}

/// What draws the effects over temporal AA's frame, its groups made ([`VfxAfterResolve::bind`]).
#[derive(Debug)]
pub(crate) struct VfxAfterBound<'a> {
    steps: &'a [ColorStep],
    sprites: Option<(&'a wgpu::RenderPipeline, SpriteBind<'a>)>,
    meshes: Option<(mesh::MeshColor<'a>, MeshBind<'a>)>,
    stateless: Option<StatelessMain<'a>>,
}

impl VfxAfterBound<'_> {
    /// Draws into `pass`, whose target is `AfterResolveTargets::frame`. `frame` and `view` are groups 0 and 1. What it
    /// drew, a quad of two triangles an instance.
    pub(crate) fn draw(
        self,
        pass: &mut wgpu::RenderPass<'_>,
        (frame, view): (&wgpu::BindGroup, &wgpu::BindGroup),
    ) -> PassCounts {
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, view, &[0]);
        let counts = draw_steps(pass, self.steps, self.sprites, self.meshes);
        match self.stateless {
            Some(stateless) => counts.plus(&stateless.draw(pass)),
            None => counts,
        }
    }
}

/// `COPY_PASS`'s copy, which the pass draws in with the measurement arm's separate outputs: the resolved frame's
/// size and format.
pub(crate) fn composed_desc(size: (u32, u32)) -> TransientDesc {
    TransientDesc {
        width: size.0,
        height: size.1,
        format: SCENE_COLOR_FORMAT,
        sample_count: 1,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST,
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    fn sprite() -> VfxSprite {
        VfxSprite {
            position: Vec3::ZERO,
            axis: Vec3::ZERO,
            rotation: 0.0,
            half_width: 0.1,
            half_length: 0.1,
            color: Vec3::ONE,
            alpha: 1.0,
            additive: 1.0,
            soft: 0.02,
            shape: VfxShape::Star,
            light: VfxLight::Lit,
            sheet: None,
        }
    }

    #[test]
    fn the_map_is_every_shape_down_to_one_texel() {
        assert_eq!(coverage_mips(1, |u, v| u * v), [vec![64]]);
        let map = generate_map(8);
        assert_eq!(map.len(), VfxShape::ALL.len());
        for mips in &map {
            let sides: Vec<usize> = mips.iter().map(Vec::len).collect();
            assert_eq!(sides, [64, 16, 4, 1]);
        }
        // Each level holds the mean of the level above, so the ring's and streak's thin strokes
        // fade with distance rather than shimmer.
        let top: f32 = map[0][0].iter().map(|&texel| f32::from(texel)).sum::<f32>() / 64.0;
        assert!((f32::from(map[0][3][0]) - top).abs() <= 2.0, "{} against {top}", map[0][3][0]);
    }

    #[test]
    fn a_sprite_packs_its_shape_and_light_into_its_flags() {
        let gpu = GpuVfxSprite::new(&sprite()).expect("finite");
        assert_eq!(gpu.flags, VfxShape::Star.layer() | LIT);
        let emissive =
            GpuVfxSprite::new(&VfxSprite { light: VfxLight::Emissive, ..sprite() }).expect("finite");
        assert_eq!(emissive.flags, VfxShape::Star.layer());
    }

    #[test]
    fn bad_values_reach_the_shaders_safe() {
        let bad = VfxSprite {
            axis: Vec3::NAN,
            rotation: f32::INFINITY,
            half_width: f32::NAN,
            half_length: -1.0,
            color: Vec3::new(f32::NAN, f32::INFINITY, -1.0),
            alpha: f32::NAN,
            additive: 2.0,
            soft: f32::NAN,
            ..sprite()
        };
        let gpu = GpuVfxSprite::new(&bad).expect("where it stands is finite");
        assert_eq!(gpu.axis, [0.0; 3]);
        assert_eq!(gpu.rotation, 0.0);
        assert_eq!(gpu.half_width, 0.0);
        assert_eq!(gpu.half_length, 0.0);
        assert_eq!(gpu.color, [0.0, COLOR_MAX, 0.0]);
        assert_eq!(gpu.alpha, 0.0);
        assert_eq!(gpu.additive, 1.0);
        assert_eq!(gpu.soft, 0.0);
        assert!(GpuVfxSprite::new(&VfxSprite { position: Vec3::NAN, ..sprite() }).is_none());
        let point = VfxRibbonPoint {
            base: Vec3::ZERO,
            tip: Vec3::Y,
            color: Vec3::NAN,
            alpha: 1.0,
            core: Vec3::INFINITY,
            core_position: 0.9,
            core_half_width: 0.05,
            glow_reach: 0.0,
            additive: 1.0,
            soft: 0.02,
            half_width: 0.0,
            ends: true,
            banded: false,
        };
        let gpu = GpuVfxRibbonPoint::new(&point).expect("finite rails");
        assert_eq!(gpu.color, [0.0; 3]);
        assert_eq!(gpu.core, [COLOR_MAX; 3]);
        assert_eq!(gpu.glow_reach, 1e-4, "it divides by this");
        assert_eq!(gpu.ends, 1);
        assert!(GpuVfxRibbonPoint::new(&VfxRibbonPoint { tip: Vec3::NAN, ..point }).is_none());
    }

    /// A sprite at `z`, along the camera's -Z, `additive` as asked.
    fn sprite_at(z: f32, additive: f32) -> GpuVfxSprite {
        let sprite = VfxSprite { position: Vec3::new(0.0, 0.0, z), additive, ..sprite() };
        GpuVfxSprite::new(&sprite).expect("finite")
    }

    /// The color draw's ranges for `sprites`, listed by their `z` and `additive` back to front, and a
    /// ribbon through each list of `z`s in `ribbons`.
    fn planned(sprites: &[(f32, f32)], ribbons: &[&[f32]]) -> Vec<Range<u32>> {
        let camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.5, 1.0, 0.05);
        let order: Vec<(f32, u32)> =
            sprites.iter().enumerate().map(|(place, &(z, _))| (-z, place as u32)).collect();
        let sprites: Vec<GpuVfxSprite> = sprites.iter().map(|&(z, a)| sprite_at(z, a)).collect();
        let mut points = Vec::new();
        for ribbon in ribbons {
            for (place, &z) in ribbon.iter().enumerate() {
                points.push(VfxRibbonPoint {
                    base: Vec3::new(place as f32, -0.5, z),
                    tip: Vec3::new(place as f32, 0.5, z),
                    color: Vec3::ONE,
                    alpha: 1.0,
                    core: Vec3::ONE,
                    core_position: 0.5,
                    core_half_width: 0.1,
                    glow_reach: 0.5,
                    additive: 0.8,
                    soft: 0.02,
                    half_width: 0.0,
                    ends: place + 1 == ribbon.len(),
                    banded: false,
                });
            }
        }
        let mut packed = Vec::new();
        pack_ribbon_points(&points, camera.position, &mut packed);
        let mut plan = DrawPlan::default();
        plan_color_draws(&sprites, &order, &packed, &camera, &mut plan);
        plan.draws
    }

    /// A plan of one range.
    fn one(range: Range<u32>) -> [Range<u32>; 1] {
        [range]
    }

    #[test]
    fn with_no_covering_sprite_or_no_ribbon_the_frame_is_one_range() {
        assert_eq!(planned(&[], &[]), [] as [Range<u32>; 0]);
        assert_eq!(planned(&[(-4.0, 1.0), (-2.0, 1.0)], &[]), one(0..2));
        assert_eq!(planned(&[(-4.0, 0.0), (-2.0, 0.0)], &[]), one(0..2));
        assert_eq!(planned(&[], &[&[-1.0, -9.0]]), one(0..2));
        // Pure light, whatever stands where, and a covering sprite with no alpha.
        assert_eq!(planned(&[(-4.0, 1.0), (-2.0, 1.0)], &[&[-9.0, -9.0]]), one(0..4));
        let gone = GpuVfxSprite { alpha: 0.0, ..sprite_at(-2.0, 0.0) };
        let camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.5, 1.0, 0.05);
        let mut plan = DrawPlan::default();
        let mut points = Vec::new();
        pack_ribbon_points(&ribbon("o|"), Vec3::Z, &mut points);
        plan_color_draws(&[gone], &[(2.0, 0)], &points, &camera, &mut plan);
        assert_eq!(plan.draws, one(0..3));
    }

    #[test]
    fn a_ribbon_nearer_than_every_covering_sprite_keeps_the_one_range() {
        assert_eq!(planned(&[(-4.0, 0.0)], &[&[-2.0, -1.0, -2.0]]), one(0..4));
    }

    #[test]
    fn a_ribbon_behind_a_covering_sprite_draws_before_it() {
        // Sprite 0, then the ribbon's points 1 to 3: the ribbon first.
        assert_eq!(planned(&[(-2.0, 0.0)], &[&[-4.0, -5.0, -4.0]]), [1..4, 0..1]);
    }

    #[test]
    fn a_ribbon_crossing_a_covering_sprite_is_cut_where_it_crosses() {
        // Its stretches read -9, -7, -5, -3 and -1 against the sprite at -6: the first two before it,
        // and the rest, with its last point's empty instance, after.
        let ribbon: &[f32] = &[-10.0, -8.0, -6.0, -4.0, -2.0, 0.0];
        assert_eq!(planned(&[(-6.0, 0.0)], &[ribbon]), [1..3, 0..1, 3..7]);
        // And back again: two runs of it behind, both before the sprite.
        let back: &[f32] = &[-8.0, -8.0, -2.0, -2.0, -8.0, -8.0];
        assert_eq!(planned(&[(-6.0, 0.0)], &[back]), [1..2, 5..7, 0..1, 2..5]);
    }

    /// Each stretch lands between the covering sprites that stand around it, and light's sprites keep
    /// their places among the others.
    #[test]
    fn stretches_go_between_the_covering_sprites_around_them() {
        // Sprites: 0 covers at -8, 1 is light at -6, 2 covers at -4. Ribbon, instances 3 to 6: its
        // stretches read -9, -5 and -2.
        let sprites = [(-8.0, 0.0), (-6.0, 1.0), (-4.0, 0.0)];
        let ribbon: &[f32] = &[-9.0, -9.0, -1.0, -3.0];
        assert_eq!(planned(&sprites, &[ribbon]), [3..4, 0..2, 4..5, 2..3, 5..7]);
    }

    #[test]
    fn a_ribbons_end_joins_nothing_and_two_ribbons_are_cut_alone() {
        // Instances: the sprite, then 1 and 2 behind it, then 3 and 4 in front.
        assert_eq!(planned(&[(-4.0, 0.0)], &[&[-6.0, -6.0], &[-2.0, -2.0]]), [1..3, 0..1, 3..5]);
        // The other way about.
        assert_eq!(planned(&[(-4.0, 0.0)], &[&[-2.0, -2.0], &[-6.0, -6.0]]), [3..5, 0..3]);
    }

    /// The stretches `points` draw, each by its two ends' place in `points`: its rails' x hold them.
    fn stretches(points: &[VfxRibbonPoint]) -> Vec<(u32, u32)> {
        let mut packed = Vec::new();
        pack_ribbon_points(points, Vec3::Z, &mut packed);
        assert!(packed.last().is_none_or(|last| last.ends == 1), "the list ends: {points:?}");
        packed
            .windows(2)
            .filter(|pair| pair[0].ends == 0)
            .map(|pair| (pair[0].base[0] as u32, pair[1].base[0] as u32))
            .collect()
    }

    /// `marks`' points in order: `o` a point, `|` a ribbon's last, and `x` and `X` the same that
    /// can't draw (the base rail's, the tip's: either leaves it out).
    fn ribbon(marks: &str) -> Vec<VfxRibbonPoint> {
        marks
            .chars()
            .enumerate()
            .map(|(place, mark)| {
                let x = Vec3::X * place as f32;
                VfxRibbonPoint {
                    base: if mark == 'x' { Vec3::NAN } else { x },
                    tip: if mark == 'X' { Vec3::INFINITY } else { x + Vec3::Y },
                    color: Vec3::ONE,
                    alpha: 1.0,
                    core: Vec3::ONE,
                    core_position: 0.5,
                    core_half_width: 0.1,
                    glow_reach: 0.5,
                    additive: 1.0,
                    soft: 0.02,
                    half_width: 0.0,
                    ends: mark == '|' || mark == 'X',
                    banded: false,
                }
            })
            .collect()
    }

    #[test]
    fn a_rejected_point_breaks_tangents_and_lighting_counts_the_whole_strip() {
        let mut points = ribbon("ooXoo|");
        for (index, point) in points.iter_mut().enumerate() {
            if index != 2 {
                point.half_width = 0.5;
            }
        }
        points[2].base = Vec3::Y;
        points[2].ends = false;
        points[0].banded = true;
        points[3].banded = true;
        points[4].banded = true;
        let mut packed = Vec::new();
        let eye = Vec3::Z * 10.0;
        pack_ribbon_points(&points, eye, &mut packed);
        assert_eq!(packed.len(), 5);
        assert_eq!(banded_strips(&packed), 2);
        let mut apart = Vec::new();
        pack_ribbon_points(&points[..2], eye, &mut apart);
        pack_ribbon_points(&points[3..], eye, &mut apart);
        for (actual, expected) in packed.iter().zip(&apart) {
            assert_eq!((actual.base, actual.tip, actual.ends), (expected.base, expected.tip, expected.ends));
        }
    }

    /// M6 N6: a point facing the camera is packed with its rails across the way its own ribbon runs there (from the
    /// point before it to the one after, neither past its ribbon's ends) and the way to the eye, `half_width` either
    /// side; a point with rails is packed as it is.
    #[test]
    fn a_facing_point_is_railed_along_its_own_ribbon() {
        let facing = |x: f32, y: f32, ends: bool| VfxRibbonPoint {
            base: Vec3::new(x, y, 0.0),
            tip: Vec3::new(x, y, 0.0),
            half_width: 0.5,
            ends,
            ..ribbon("o")[0]
        };
        // A ribbon along X, then one up Y beside it; the eye far up Z, and a trail's point with its rails last.
        let mut points = vec![facing(0.0, 0.0, false), facing(1.0, 0.0, false), facing(2.0, 0.0, true)];
        points.extend([facing(5.0, 0.0, false), facing(5.0, 1.0, true)]);
        points.push(ribbon("|")[0]);
        let mut packed = Vec::new();
        pack_ribbon_points(&points, Vec3::new(1.0, 0.0, 100.0), &mut packed);
        assert_eq!(packed.len(), 6);
        let rails = |index: usize| (Vec3::from(packed[index].base), Vec3::from(packed[index].tip));
        for (index, point) in points.iter().enumerate().take(3) {
            let (base, tip) = rails(index);
            assert!((base - tip).normalize().dot(Vec3::Y).abs() > 0.999, "{index}: across X");
            assert!(((base + tip) / 2.0 - point.base).length() < 1e-3 && (base - tip).length() > 0.99);
        }
        for index in 3..5 {
            let (base, tip) = rails(index);
            assert!(
                (base - tip).normalize().dot(Vec3::X).abs() > 0.999,
                "{index}: across Y, not toward the X one"
            );
        }
        assert_eq!(rails(5), (Vec3::new(0.0, 0.0, 0.0), Vec3::Y), "a railed point as it is");
        assert_eq!(packed.iter().map(|point| point.ends).collect::<Vec<_>>(), [0, 0, 1, 0, 1, 1]);
    }

    /// M6 N6: a standing ribbon's newest two points on one spot (read back a whole step, the newest at its birth) take
    /// the way past them, so the head's rails lie as its neighbour's do; a ribbon all on one spot takes one side
    /// throughout; and no stretch's rails cross, its two sides on one side of it as the eye sees it, however sharply
    /// it turns: a triangle closing on itself seen from above (where a side kept within a right angle of the one
    /// before crosses its middle stretch), and a hashed walk of forty one-metre stretches seen from eight eyes about
    /// it, which mostly drifts (the hash's salt mixes only its low bits: 31 of its 39 turns are under 21°) with four
    /// hairpins and four right angles among them.
    #[test]
    fn a_ribbon_on_one_spot_keeps_its_rails_and_none_cross() {
        let facing = |base: Vec3, ends: bool| VfxRibbonPoint {
            base,
            tip: base,
            half_width: 0.5,
            ends,
            ..ribbon("o")[0]
        };
        let along_x = |x: f32, ends: bool| facing(Vec3::new(x, 0.0, 0.0), ends);
        let sides = |points: &[VfxRibbonPoint], eye: Vec3| {
            let mut packed = Vec::new();
            pack_ribbon_points(points, eye, &mut packed);
            packed.iter().map(|point| Vec3::from(point.tip) - Vec3::from(point.base)).collect::<Vec<_>>()
        };
        // The stretches whose two sides lie either side of the plane through them and the eye: those that cross.
        let crossed = |points: &[VfxRibbonPoint], eye: Vec3| {
            let across = sides(points, eye);
            (1..points.len())
                .filter(|&at| !points[at - 1].ends)
                .filter(|&at| {
                    let (from, to) = (points[at - 1].base, points[at].base);
                    let normal = (to - from).cross(eye - to).normalize();
                    let (here, there) =
                        (across[at].normalize().dot(normal), across[at - 1].normalize().dot(normal));
                    here.abs() > 1e-3 && there.abs() > 1e-3 && here.signum() != there.signum()
                })
                .collect::<Vec<_>>()
        };
        // The head and the point before it on one spot, the eye up Z: every rail across Y, one way.
        let head = [along_x(0.0, false), along_x(1.0, false), along_x(2.0, false), along_x(2.0, true)];
        let across = sides(&head, Vec3::new(1.0, 0.0, 100.0));
        for (index, side) in across.iter().enumerate() {
            assert!(
                side.normalize().dot(across[0].normalize()) > 0.999,
                "{index}: {side} against {}",
                across[0]
            );
            assert!((side.length() - 1.0).abs() < 1e-5, "{index}");
        }
        // A whole ribbon on one spot: one side throughout.
        let still = [along_x(3.0, false), along_x(3.0, false), along_x(3.0, true)];
        let across = sides(&still, Vec3::new(3.0, 0.0, 10.0));
        assert!(across.windows(2).all(|pair| pair[0] == pair[1]), "{across:?}");
        // The triangle closing on itself, from above.
        let triangle = [
            facing(Vec3::ZERO, false),
            facing(Vec3::X, false),
            facing(Vec3::new(0.5, 0.866, 0.0), false),
            facing(Vec3::ZERO, true),
        ];
        assert_eq!(crossed(&triangle, Vec3::new(0.4, 0.3, 10.0)), Vec::<usize>::new());
        // A hash's directions, each stretch a metre, seen from eight eyes about it: mostly a drift, with four
        // hairpins and four right angles.
        let mut at = Vec3::ZERO;
        let turns = (0..40_u32)
            .map(|index| {
                let hash = |salt: u32| {
                    let mixed = (index.wrapping_mul(2_654_435_761) ^ salt).wrapping_mul(2_246_822_519);
                    (mixed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
                };
                at += Vec3::new(hash(1), hash(2), hash(3)).normalize();
                facing(at, index == 39)
            })
            .collect::<Vec<_>>();
        for eye in [-1.0_f32, 1.0].into_iter().flat_map(|x| {
            [-1.0_f32, 1.0].into_iter().flat_map(move |y| [-1.0_f32, 1.0].map(|z| Vec3::new(x, y, z) * 30.0))
        }) {
            assert_eq!(crossed(&turns, eye), Vec::<usize>::new(), "{eye}");
        }
    }

    /// Every stretch drawn joins points the list holds side by side, in one ribbon, however many
    /// are left out and wherever (review REN-002).
    #[test]
    fn a_stretch_joins_only_points_side_by_side() {
        let table: &[(&str, &[(u32, u32)])] = &[
            ("oo|oo|", &[(0, 1), (1, 2), (3, 4), (4, 5)]),
            // A ribbon's last point left out, which held the two ribbons apart.
            ("oXoo|", &[(2, 3), (3, 4)]),
            ("ooXoo|", &[(0, 1), (3, 4), (4, 5)]),
            // Its first, and a point inside it.
            ("xoo|", &[(1, 2), (2, 3)]),
            ("oo|xoo|", &[(0, 1), (1, 2), (4, 5), (5, 6)]),
            ("ooxoo|", &[(0, 1), (3, 4), (4, 5)]),
            // More than one in a row, and a whole ribbon.
            ("ooxxoo|", &[(0, 1), (4, 5), (5, 6)]),
            ("oxXoo|", &[(3, 4), (4, 5)]),
            ("xXoo|", &[(2, 3), (3, 4)]),
            ("oo|xXoo|", &[(0, 1), (1, 2), (5, 6), (6, 7)]),
            // The list's last.
            ("oo|ooX", &[(0, 1), (1, 2), (3, 4)]),
            ("ooX", &[(0, 1)]),
            // Nothing left to join.
            ("oxX", &[]),
            ("xX", &[]),
            ("", &[]),
        ];
        for (marks, expected) in table {
            assert_eq!(stretches(&ribbon(marks)), *expected, "{marks}");
        }
    }

    /// A list cut short by a buffer's limit ends where it was cut.
    #[test]
    fn a_list_cut_short_still_ends() {
        let points = ribbon("ooooo|");
        assert_eq!(stretches(&points[..3]), [(0, 1), (1, 2)]);
    }

    /// M6 E1: every corner `vfx.wgsl`'s `vfx_sprite_vertex` places, from the sprite as the renderer packs it, lies in
    /// the box `VfxBound::hold_sprite` gives its effect, facing the camera turned any way or stretched along any
    /// axis, seen from anywhere. The corners are worked out here as the shader does, and the shader's lines are held
    /// to these: a change to how a sprite's corners lie (a size multiplier, a wobble) fails here until the bound
    /// holds it again.
    #[test]
    fn every_corner_the_sprite_vertex_places_lies_in_its_effects_bound() {
        use glam::{EulerRot, Quat, Vec2};
        // `vfx_clip` and `vfx_sprite_vertex` up to its clip position, as one block each: any edit to where a sprite's
        // corners land (a line added, a size multiplier, a wobble, another facing) fails here until the bound is
        // checked against it and these copies follow.
        const CLIP: &str = r#"fn vfx_clip(world: vec3<f32>) -> vec4<f32> {
    if VFX_AFTER_RESOLVE {
        return view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
    }
    return view.clip_from_world * vec4<f32>(world, 1.0);
}"#;
        const VERTEX: &str = r#"fn vfx_sprite_vertex(index: u32, corner: vec2<f32>) -> VfxVaryings {
    let sprite = vfx_sprites[index];
    let local = (corner * 2.0 - 1.0) * vec2<f32>(sprite.half_width, sprite.half_length);
    // The camera's axes in the world: the view matrix's rows.
    let v = view.view_from_world;
    let right = vec3<f32>(v[0].x, v[1].x, v[2].x);
    let up = vec3<f32>(v[0].y, v[1].y, v[2].y);
    var world: vec3<f32>;
    if all(sprite.axis == vec3<f32>(0.0)) {
        let c = cos(sprite.rotation);
        let s = sin(sprite.rotation);
        world = sprite.position + right * (c * local.x - s * local.y) + up * (s * local.x + c * local.y);
    } else {
        // Its length along the axis, its width turned as far toward the camera as that leaves.
        let along = safe_normalize(sprite.axis);
        let side = safe_normalize(cross(along, view.position.xyz - sprite.position));
        world = sprite.position + side * local.x + along * local.y;
    }
    var color = sprite.color * vfx.emissive;
    if (sprite.flags & VFX_LIT) != 0u {
        color = sprite.color * (ambient_light(vec3<f32>(0.0, 0.5, 0.0)) + frame.sun_radiance.rgb * VFX_LIT_KEY);
    }
    var out: VfxVaryings;
    out.clip_position = vfx_clip(world);"#;
        let shader = include_str!("../shaders/vfx.wgsl");
        for (name, block) in [("vfx_clip", CLIP), ("vfx_sprite_vertex", VERTEX)] {
            assert!(
                shader.contains(block),
                "`vfx.wgsl`'s `{name}` changed: check `VfxBound::hold_sprite` still holds every corner it places, \
                 then copy it here"
            );
        }
        let eyes = [Vec3::new(5.0, 1.0, 4.0), Vec3::new(-3.0, 9.0, -2.0), Vec3::new(1.0, 2.0, 30.0)];
        for (index, (width, length)) in
            [(0.3, 0.4), (0.0, 1.0), (2.0, 0.01), (-1.0, 0.5)].into_iter().enumerate()
        {
            for step in 0..24 {
                let angle = step as f32 * std::f32::consts::TAU / 24.0;
                let axis =
                    if step % 2 == 0 { Vec3::ZERO } else { Vec3::new(angle.cos(), 0.7, angle.sin()) * 3.0 };
                let source = VfxSprite {
                    position: Vec3::new(1.0, 2.0, -3.0),
                    axis,
                    rotation: angle,
                    half_width: width,
                    half_length: length,
                    ..sprite()
                };
                let packed = GpuVfxSprite::new(&source).expect("packed");
                let mut bound = sapphire_look::VfxBound::EMPTY;
                bound.hold_sprite(&source);
                let turn = Quat::from_euler(EulerRot::YXZ, angle, angle * 0.5, angle * 0.25);
                let (right, up) = (turn * Vec3::X, turn * Vec3::Y);
                let position = Vec3::from(packed.position);
                for eye in eyes {
                    for corner in [Vec2::ZERO, Vec2::X, Vec2::Y, Vec2::ONE] {
                        let local = (corner * 2.0 - 1.0) * Vec2::new(packed.half_width, packed.half_length);
                        let world = if Vec3::from(packed.axis) == Vec3::ZERO {
                            let (s, c) = packed.rotation.sin_cos();
                            position + right * (c * local.x - s * local.y) + up * (s * local.x + c * local.y)
                        } else {
                            let along = Vec3::from(packed.axis).normalize_or_zero();
                            let side = along.cross(eye - position).normalize_or_zero();
                            position + side * local.x + along * local.y
                        };
                        let inside =
                            world.cmpge(bound.min - 1e-4).all() && world.cmple(bound.max + 1e-4).all();
                        assert!(inside, "sprite {index}, step {step}: {world} outside {bound:?}");
                    }
                }
            }
        }
    }
}
