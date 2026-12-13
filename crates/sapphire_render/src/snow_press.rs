//! Deep snow's press (M6 V8a; spec §5.12 "Snow, sand and ice", m6-plan §3 "Snow, sand and ice"): a channel of
//! grass's one interaction buffer ([`grass_trail`](crate::grass_trail)) where characters' bodies press trenches
//! into the snow, which falling snow fills back.
//!
//! # The press
//!
//! An `R16Unorm` square of [`SnowPressSettings::texels`] a side over the trail's extent
//! ([`GrassTrailSettings::extent`], 32 m), about the same eye and by the same rule: its first texel's cell is
//! the trail's [`origin`](crate::grass_trail::origin) at its own texels, a texel holds the cell
//! [`cell_of`] wraps it to, and the refill starts at rest each texel
//! [`brought_in`](crate::grass_trail::brought_in) says the camera's move brought in. 512 over 32 m on the
//! desktops (6.25 cm a texel), 256 on Mobile-High, none on Mobile-Low (spec §3.4), with last frame's copy beside
//! it, as the trail keeps one. A texel holds how far bodies have pressed the snow there, in whole units of
//! 1/65535: 0 is untouched snow (rest), 65535 pressed to the ground. What snow lies there and how deep is the
//! cover's ([`Weather::snow`](sapphire_look::Weather::snow)): the press is a share of it.
//!
//! # A frame
//!
//! Drawn in the trail's pass, `grass trail` ([`PASS`](crate::grass_trail::PASS)), after the trail: the press is
//! copied aside, then one full-screen draw of its own (`snow_press.wgsl`; its texels never match the trail's,
//! 512 against 256) reads the copy, starts the texels the move brought in at rest, fills the rest back by the frame's whole units
//! of snowfall, and keeps each body's press where it presses deeper than what's there.
//!
//! - **Bodies:** the trail's, the same frame's (`TrailUniforms::bodies`, nearest the eye first, at most
//!   [`MAX_TRAIL_BODIES`], each with its speed read from last frame's place): a body in the air presses nothing,
//!   and each other one's footprint, swept from where it stood the frame before as the trail's flatten is, presses
//!   as deep as its push (the trail's: a standing body's [`STANDING_PUSH`](crate::grass_trail::STANDING_PUSH),
//!   more as it runs) times its girth over [`FULL_PRESS_RADIUS`], the only weight the packet carries: a person
//!   standing presses under half the snow, running three quarters, a heavy body or a landing (three radii) all of
//!   it.
//! - **Snowfall:** the frame's falling snow ([`snowfall`], the precipitation's snow layers' density) fills a
//!   pressed texel back, the whole press over [`FILL_SECONDS`] under the heaviest snow (as V7's prints fill), in
//!   whole units of the clock ([`relax_units`]), so the fill holds at any frame rate; nothing fills it while no
//!   snow falls.
//!
//! A frame that presses nothing, fills nothing and brings nothing in draws nothing: the press stays as it was.
//!
//! # Lost frames
//!
//! As the trail's: [`PressFrames`] keeps what the last frame that ran left (through a [`TrailFrames`] of its
//! own), and the renderer's `settle_last_frame` drops a lost frame's pushes and fill ([`PressFrames::frame_lost`]).
//!
//! # Where it is made
//!
//! Its one pipeline is built where a load declares a cover (the inventory's `cover_surfaces`, V5's
//! `WeatherSystem::may_cover`) by that load's warm-up, on every tier (so a rise from Mobile-Low builds it at the
//! tier change), and carried through tier changes and shader edits: from then on the renderer keeps it, so no
//! later zone waits on a build. Its textures and its draw are the zone's: only while the zone on stage may lay a
//! cover (the stage's `may_cover`, its plan's or a tool's weather, which it gives the renderer at the zone's change
//! and each frame: `Renderer::reset_interaction_buffer` and `Renderer::declare_cover`), on a tier with texels and a
//! device that renders `R16Unorm` as a target (`GpuContext::format_support`'s `renderable`: the 16-bit norm feature
//! alone promises sampling, not a render attachment). A zone without a cover holds no texture and draws nothing.
//! Off ([`SnowPressSettings::OFF`], `--snow-press off`) nothing is made.
//!
//! # Who reads it
//!
//! The weather's cover draws it as trenches (M6 V8b, the [`trenches`] module): the environment's and
//! terrain's cover pipelines and the footprints' stamps, from a storage buffer in the world's frame group that a
//! refill's texels are copied into, since no fragment stage there has a texture slot left. The foliage field's group 2
//! binds the texture after the trail (whose bindings are 6 to 8): the press at 9 and its uniforms at 10
//! (`group_entries`), to the vertex stages as the trail is, so foliage's scene group does too; nothing reads those
//! yet. A reader finds a texel as the refill does: the cell `floor(p / grid.x)` inside the square from `origin.xy`, at
//! texel `cell mod counts.x`, read as `round(r * 65535)` units; a square of no texels (a 1 × 1 stand-in at rest) reads
//! no press.
//!
//! # Counters (R9)
//!
//! [`SnowPressStats`], in [`GrassTrailStats::press`](crate::GrassTrailStats): the bodies pressed, the texels the
//! refill wrote and the refills drawn this frame, the bytes copied for the trenches, the texels brought in, the
//! trenches in view, the bytes (the memory ledger's `snow press`) and its pipeline.

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_look::{PrecipitationKind, WindField};
use sapphire_math::Frustum;
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::CharacterBody;
use crate::grass_trail::{
    GrassTrailSettings, MAX_TRAIL_BODIES, TrailBody, TrailFrames, cell_of, relax_units,
};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::precipitation::PrecipitationFrame;
use crate::shaders::{self, Program, ShaderSources};
use crate::trenches::{self, TrenchBuffer, TrenchMarks};

/// The press's format: how far the snow is pressed.
pub const PRESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R16Unorm;
/// A texel pressed to the ground, in units.
pub const PRESS_UNITS: u16 = u16::MAX;
/// Seconds the heaviest snowfall takes to fill a whole press back (V7's prints fill over the same).
pub const FILL_SECONDS: f64 = 12.0;
/// A body's radius, in metres, at which its push presses the snow to the ground: the weight its girth stands for.
pub const FULL_PRESS_RADIUS: f32 = 0.4;
/// The refill's label, inside the trail's pass.
const LABEL: &str = "snow press";

/// Deep snow's press on a tier (`tiers.ron`'s `snow_press`, see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct SnowPressSettings {
    /// Texels a side of the press over the trail's extent, a power of two from 128 to 1024; 0 for none.
    pub texels: u32,
    /// Further reads of the press a trench's pixel takes along the sight (M6 V8b, the
    /// [`trenches`] module), so a trench hides its near wall: up to 4, 0 for none.
    pub relief: u32,
}

impl Default for SnowPressSettings {
    /// The desktops': 512 texels, and trenches with 4 reads of relief.
    fn default() -> Self {
        Self { texels: 512, relief: 4 }
    }
}

impl SnowPressSettings {
    /// No press: the sandbox's `--snow-press off`, and Mobile-Low.
    pub const OFF: Self = Self { texels: 0, relief: 0 };

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.texels != 0 && !(self.texels.is_power_of_two() && (128..=1024).contains(&self.texels)) {
            return Err(("snow_press.texels", "must be 0 or a power of two from 128 to 1024"));
        }
        if self.relief > 4 {
            return Err(("snow_press.relief", "must be 4 at most"));
        }
        Ok(())
    }

    /// The square it lays over `trail`'s extent, about the same eye: the grid the trail's
    /// [`origin`](crate::grass_trail::origin) and [`PressFrames::frame`] address it by.
    pub fn grid(&self, trail: &GrassTrailSettings) -> GrassTrailSettings {
        GrassTrailSettings { texels: self.texels, extent: trail.extent, near_bodies: 0 }
    }

    /// The press's bytes: the press, last frame's copy and the trenches' buffer (M6 V8b).
    pub fn bytes(&self) -> u64 {
        2 * 2 * u64::from(self.texels) * u64::from(self.texels) + TrenchBuffer::bytes(self.texels)
    }

    /// The cover pipelines' trenches constant (M6 V8b): the most reads of the press a pixel takes. None on a tier
    /// without a press, whose pipelines are the shaders as they were before trenches.
    pub(crate) fn trench_constant(&self) -> Option<(&'static str, f64)> {
        (self.texels > 0).then(|| (trenches::CONSTANT, f64::from(1 + self.relief)))
    }
}

/// The press's counters (R9) for a frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SnowPressStats {
    /// Bodies pressed this frame.
    pub bodies: u32,
    /// Texels the refill wrote this frame: every texel of the press on a frame that draws it.
    pub texels: u32,
    /// Refills drawn: 1 on a frame that draws the press.
    pub refills: u32,
    /// Texels the camera's move brought in, started at rest.
    pub texels_brought_in: u32,
    /// 1 on a frame that started the press over, every texel at rest: its first, and the first after a zone's
    /// change ([`Renderer::reset_interaction_buffer`](crate::Renderer::reset_interaction_buffer)), a tier's or a
    /// frame that couldn't draw it.
    pub started: u32,
    /// Bytes copied from the press for the trenches (M6 V8b): the whole press on a frame that draws it.
    pub copied: u64,
    /// Square metres of ground with a trench in them that the main view looks at (M6 V8b), while the weather's snow
    /// lies: counted on the CPU from the bodies that pressed them, whatever stands before them or over them.
    pub trenches: u32,
    /// The press's bytes, both textures and the trenches' buffer; 0 without one.
    pub bytes: u64,
    /// Pipelines built: the refill's.
    pub pipelines: u32,
}

/// How much snow falls this frame, 0 to 1: the precipitation's snow layers' density, summed.
pub fn snowfall(precipitation: &PrecipitationFrame) -> f32 {
    let snow = precipitation.layers.iter().flatten().filter(|layer| layer.kind == PrecipitationKind::Snow);
    let density: f32 = snow.map(|layer| if layer.density > 0.0 { layer.density } else { 0.0 }).sum();
    density.min(1.0)
}

/// The press's uniform block (`snow_press.wgsl`'s `SnowPressUniforms`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct PressUniforms {
    /// The square's first cell this frame (x, z) and last frame's (z, w).
    pub origin: [i32; 4],
    /// Metres a texel, and the seconds a moving body's footprint is swept over (0 on a first frame or after a
    /// hitch); the rest unused.
    pub grid: [f32; 4],
    /// Texels a side, bodies, and 1 where every texel starts at rest (the press's first frame); the fourth unused.
    pub counts: [u32; 4],
    /// The units snowfall fills back this frame; the rest unused.
    pub fill: [u32; 4],
    /// Each body's ground point and radius, and its velocity across the ground and how deep it presses (0 to 1):
    /// `motion` is `[x, z, depth, 0]`.
    pub bodies: [TrailBody; MAX_TRAIL_BODIES],
}

const _: () = assert!(size_of::<PressUniforms>() == 320, "snow_press.wgsl's SnowPressUniforms");

impl Default for PressUniforms {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// What one frame writes ([`PressFrames::frame`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PressFrame {
    pub uniforms: PressUniforms,
    /// Texels the move brought in (every texel on a first frame).
    pub brought_in: u32,
}

impl PressFrame {
    /// Whether the refill changes anything: a body presses, snow fills, the move brings texels in, or the press
    /// starts over. A frame that doesn't draws nothing.
    pub fn writes(&self) -> bool {
        let counts = self.uniforms.counts;
        counts[1] > 0 || counts[2] != 0 || self.uniforms.fill[0] > 0 || self.brought_in > 0
    }
}

/// The press's frames on the CPU: what each writes, from the packet's bodies, snowfall and clock alone. Its
/// origin, its bodies and their speeds, and its lost frames are the trail's ([`TrailFrames`], at the press's own
/// texels and with no blasts), its fill and depths its own.
#[derive(Clone, Debug, Default)]
pub struct PressFrames {
    frames: TrailFrames,
}

impl PressFrames {
    /// The frame at presentation time `time` with the main view's eye at `eye`, on the press's `grid`
    /// ([`SnowPressSettings::grid`]), with `bodies` (each character's capsule, any order, repeats allowed) and
    /// `snowfall` (0 to 1) falling.
    pub fn frame<'b>(
        &mut self,
        grid: &GrassTrailSettings,
        time: f64,
        eye: Vec3,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
        snowfall: f32,
    ) -> PressFrame {
        let trail = self.frames.frame(grid, time, eye, bodies, &WindField::CALM);
        let from = trail.uniforms;
        let falling = if snowfall > 0.0 { f64::from(snowfall.min(1.0)) } else { 0.0 };
        let fill = trail.then.map_or(0, |then| {
            relax_units(then, time, f64::from(PRESS_UNITS) * falling, FILL_SECONDS)
                .min(u32::from(PRESS_UNITS))
        });
        let mut uniforms = PressUniforms {
            origin: from.origin,
            grid: from.grid,
            counts: [from.counts[0], from.counts[1], from.counts[3], 0],
            fill: [fill, 0, 0, 0],
            ..PressUniforms::default()
        };
        for (press, body) in uniforms.bodies.iter_mut().zip(&from.bodies).take(from.counts[1] as usize) {
            let depth = (body.motion[2] * body.base[3] / FULL_PRESS_RADIUS).min(1.0);
            *press = TrailBody { base: body.base, motion: [body.motion[0], body.motion[1], depth, 0.0] };
        }
        PressFrame { uniforms, brought_in: trail.brought_in }
    }

    /// The last frame made never ran: the next carries on from the one before it.
    pub fn frame_lost(&mut self) {
        self.frames.frame_lost();
    }

    /// Starts over: the next frame clears the press and reads every body as standing.
    pub fn reset(&mut self) {
        self.frames.reset();
    }
}

/// WGSL's `smoothstep`.
fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How deep `body` presses at ground point `p` (`snow_press.wgsl`'s `press_body`).
fn press_body(body: &TrailBody, p: [f32; 2], sweep: f32) -> f32 {
    let swept = [body.motion[0] * sweep, body.motion[1] * sweep];
    let was = [body.base[0] - swept[0], body.base[2] - swept[1]];
    let off = [p[0] - was[0], p[1] - was[1]];
    let length_squared = swept[0] * swept[0] + swept[1] * swept[1];
    let along = ((off[0] * swept[0] + off[1] * swept[1]) / length_squared.max(1e-12)).clamp(0.0, 1.0);
    let away = [off[0] - swept[0] * along, off[1] - swept[1] * along];
    let distance = (away[0] * away[0] + away[1] * away[1]).sqrt();
    let radius = body.base[3];
    (1.0 - smoothstep(0.25 * radius, 1.1 * radius, distance)) * body.motion[2]
}

/// What the refill writes at `texel`, which held `previous` last frame: the CPU twin of `fs_snow_press`, to
/// within a unit of the GPU's rounding.
pub fn press_texel(previous: u16, texel: [u32; 2], uniforms: &PressUniforms) -> u16 {
    let n = uniforms.counts[0];
    let now = cell_of(texel, [uniforms.origin[0], uniforms.origin[1]], n);
    let then = cell_of(texel, [uniforms.origin[2], uniforms.origin[3]], n);
    let kept = if uniforms.counts[2] != 0 || now != then { 0 } else { i64::from(previous) };
    let filled = (kept - i64::from(uniforms.fill[0])).max(0);
    let size = uniforms.grid[0];
    let p = [(now[0] as f32 + 0.5) * size, (now[1] as f32 + 0.5) * size];
    let bodies = (uniforms.counts[1] as usize).min(MAX_TRAIL_BODIES);
    let pressed = uniforms.bodies[..bodies]
        .iter()
        .map(|body| press_body(body, p, uniforms.grid[1]))
        .fold(0.0_f32, f32::max);
    let units = (pressed * f32::from(PRESS_UNITS)).round() as i64;
    filled.max(units).clamp(0, i64::from(PRESS_UNITS)) as u16
}

/// The refill's group 0 (`snow_press.wgsl`): its uniforms (0) and last frame's copy (1).
fn refill_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let fragment = wgpu::ShaderStages::FRAGMENT;
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(LABEL),
        entries: &[uniform_entry(0, fragment), texture_entry(1, fragment)],
    })
}

/// Foliage's group 2 entries for the press, after the trail's
/// ([`group_entries`](crate::grass_trail::group_entries)), the field's and foliage's scene group alike: the press (9) and its uniforms (10), to the vertex stages as the trail is (a
/// fragment stage's sampled textures are scarcer: foliage's has four left at the downlevel floor).
pub(crate) fn group_entries() -> [wgpu::BindGroupLayoutEntry; 2] {
    let vertex = wgpu::ShaderStages::VERTEX;
    [texture_entry(9, vertex), uniform_entry(10, vertex)]
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: std::num::NonZeroU64::new(size_of::<PressUniforms>() as u64),
        },
        count: None,
    }
}

fn texture_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// Builds the refill's one pipeline on `layout` ([`SnowPress::pipeline_layout`]).
pub(crate) fn build_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    sources: &ShaderSources,
    builds: &PipelineBuilds,
) -> wgpu::RenderPipeline {
    let module = shaders::module(device, Program::SnowPress, sources);
    builds.render(
        device,
        PipelineFamily::Mesh,
        &wgpu::RenderPipelineDescriptor {
            label: Some(LABEL),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_snow_press"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_snow_press"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: PRESS_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::RED,
                })],
            }),
            multiview_mask: None,
            cache: builds.cache(),
        },
    )
}

/// What the press's frame reads from the renderer's packet and settings.
pub(crate) struct PressInputs {
    pub settings: SnowPressSettings,
    /// The square it lays: [`SnowPressSettings::grid`] over the trail's.
    pub grid: GrassTrailSettings,
    /// A load declared it (a zone whose weather may lay a cover).
    pub declared: bool,
    /// Presentation time, in seconds.
    pub time: f64,
    /// How much snow falls, 0 to 1 ([`snowfall`]).
    pub snowfall: f32,
    /// What the main view looks at while the weather's snow lies (M6 V8b), to count the trenches in it.
    pub trenches_in: Option<Frustum>,
}

/// What the field's groups bind of the press.
pub(crate) struct PressBindings<'a> {
    pub current: &'a wgpu::TextureView,
    pub uniforms: &'a wgpu::Buffer,
}

/// The press's GPU side: the press and last frame's copy, the uniform block, the refill's pipeline and group.
pub(crate) struct SnowPress {
    /// The square allocated: no texels while there is no press.
    grid: GrassTrailSettings,
    frames: PressFrames,
    uniforms: wgpu::Buffer,
    /// What the uniforms hold, as last written (a lost frame's write lands too): rest while there is no press,
    /// and written again whenever the origin moves, so a reader never pairs the texels with another square.
    written: PressUniforms,
    /// The press the field binds, and last frame's copy the refill reads; a 1 × 1 stand-in each while there is
    /// no press, at rest.
    current: wgpu::Texture,
    previous: wgpu::Texture,
    current_view: wgpu::TextureView,
    /// The press as the cover's pipelines read it (M6 V8b), and the ground it holds trenches in.
    trenches: TrenchBuffer,
    marks: TrenchMarks,
    /// The trenches' header as last placed: the square and the bounds.
    placed: Option<(PressUniforms, [f32; 4])>,
    /// Turned when the textures are made again, so the field's group and the world's frame group are made again.
    generation: u64,
    refill_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    refill_group: wgpu::BindGroup,
    pipeline: Option<wgpu::RenderPipeline>,
    /// Whether the device renders [`PRESS_FORMAT`].
    renders: bool,
    /// This frame's: whether the press is drawn.
    draws: bool,
    stats: SnowPressStats,
}

impl SnowPress {
    /// `renders`: whether the device renders [`PRESS_FORMAT`] as a target (`GpuContext::format_support`'s
    /// `renderable`, which the feature bit alone doesn't promise); without it there is never a press.
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue, renders: bool) -> Self {
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(LABEL),
            size: size_of::<PressUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&uniforms, 0, bytemuck::bytes_of(&PressUniforms::default()));
        let refill_layout = refill_layout(device);
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(LABEL),
            bind_group_layouts: &[Some(&refill_layout)],
            immediate_size: 0,
        });
        let (current, previous) = (stand_in(device, queue), stand_in(device, queue));
        let current_view = current.create_view(&wgpu::TextureViewDescriptor::default());
        let refill_group = refill_group(device, &refill_layout, &uniforms, &previous);
        Self {
            grid: GrassTrailSettings { texels: 0, ..GrassTrailSettings::OFF },
            frames: PressFrames::default(),
            uniforms,
            written: PressUniforms::default(),
            current,
            previous,
            current_view,
            trenches: TrenchBuffer::new(device, 0),
            marks: TrenchMarks::default(),
            placed: None,
            generation: 0,
            refill_layout,
            pipeline_layout,
            refill_group,
            pipeline: None,
            renders,
            draws: false,
            stats: SnowPressStats::default(),
        }
    }

    /// What the field's groups bind.
    pub(crate) fn bindings(&self) -> PressBindings<'_> {
        PressBindings { current: &self.current_view, uniforms: &self.uniforms }
    }

    /// What the world's frame group binds of it (M6 V8b).
    pub(crate) fn trenches(&self) -> &wgpu::Buffer {
        self.trenches.buffer()
    }

    /// Turned when the textures are made again.
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether the device renders the press's format as a target (`format_support`'s `renderable`): without it
    /// there is no press.
    pub(crate) fn renders(&self) -> bool {
        self.renders
    }

    /// The layout the refill's pipeline is built on.
    pub(crate) fn pipeline_layout(&self) -> &wgpu::PipelineLayout {
        &self.pipeline_layout
    }

    /// Whether the refill's pipeline is built.
    pub(crate) fn has_pipeline(&self) -> bool {
        self.pipeline.is_some()
    }

    /// Takes the refill's pipeline.
    pub(crate) fn set_pipeline(&mut self, pipeline: Option<wgpu::RenderPipeline>) {
        self.pipeline = pipeline;
    }

    /// Takes the refill's pipeline out, for a tier change's swap.
    pub(crate) fn take_pipeline(&mut self) -> Option<wgpu::RenderPipeline> {
        self.pipeline.take()
    }

    /// The frame's press: with a declaring load, the tier's texels, a device that renders the press and its
    /// pipeline, the textures fitted and the writes laid out for [`Self::record`]; otherwise none, its textures
    /// let go. With no main view (`eye` none) nothing is drawn, and the next frame that draws starts over.
    pub(crate) fn prepare<'b>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: &PressInputs,
        eye: Option<Vec3>,
        bodies: impl IntoIterator<Item = &'b CharacterBody>,
    ) {
        profiling::scope!("SnowPress::prepare");
        let made = inputs.declared && self.renders && inputs.settings.texels > 0 && self.pipeline.is_some();
        let grid = GrassTrailSettings { texels: if made { inputs.grid.texels } else { 0 }, ..inputs.grid };
        self.draws = false;
        if grid.texels != self.grid.texels || (made && grid != self.grid) {
            self.grid = grid;
            self.frames.reset();
            self.fit(device, queue);
        }
        let pipelines = u32::from(self.pipeline.is_some());
        let bytes = self.bytes();
        let Some(eye) = eye.filter(|_| self.grid.texels > 0) else {
            self.frames.reset();
            self.marks.clear();
            // Whatever reads the press reads rest: a square of no texels.
            if self.grid.texels == 0 {
                self.write(queue, PressUniforms::default());
            }
            self.place(queue);
            self.stats = SnowPressStats { bytes, pipelines, ..SnowPressStats::default() };
            return;
        };
        let frame = self.frames.frame(&self.grid, inputs.time, eye, bodies, inputs.snowfall);
        self.draws = frame.writes();
        if self.draws || frame.uniforms.origin != self.written.origin {
            self.write(queue, frame.uniforms);
        }
        self.marks.frame(&frame.uniforms, &self.grid);
        self.place(queue);
        let draws = u32::from(self.draws);
        self.stats = SnowPressStats {
            bodies: frame.uniforms.counts[1],
            texels: draws * self.grid.texels * self.grid.texels,
            refills: draws,
            texels_brought_in: frame.brought_in,
            started: draws * frame.uniforms.counts[2],
            copied: u64::from(draws) * self.trenches.copied(),
            trenches: inputs.trenches_in.map_or(0, |frustum| self.marks.in_view(&frustum)),
            bytes,
            pipelines,
        };
    }

    /// The last frame prepared never ran: the next carries on from the press as the last one that ran left it.
    pub(crate) fn frame_lost(&mut self) {
        self.frames.frame_lost();
        self.marks.frame_lost();
    }

    /// The last frame prepared ran: its trenches' marks are kept, whatever a later frame that prepared nothing does.
    pub(crate) fn frame_ran(&mut self) {
        self.marks.frame_ran();
    }

    fn write(&mut self, queue: &wgpu::Queue, uniforms: PressUniforms) {
        if uniforms != self.written {
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&uniforms));
            self.written = uniforms;
        }
    }

    /// The trenches' header: where the square lies as last written, and the bounds of what's pressed in it.
    fn place(&mut self, queue: &wgpu::Queue) {
        let placed = (self.written, self.marks.bounds(self.written.grid[0]));
        if Some(placed) != self.placed {
            self.trenches.place(queue, &placed.0, placed.1);
            self.placed = Some(placed);
        }
    }

    /// Starts over at a zone's change: the next frame that draws sets every texel at rest, so no zone shows the
    /// last one's trenches.
    pub(crate) fn reset(&mut self) {
        self.frames.reset();
    }

    fn bytes(&self) -> u64 {
        SnowPressSettings { texels: self.grid.texels, relief: 0 }.bytes()
    }

    /// Makes the textures for the square: the press's two, or the stand-ins, every texel at rest.
    fn fit(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        let texels = self.grid.texels;
        let (current, previous) = if texels == 0 {
            (stand_in(device, queue), stand_in(device, queue))
        } else {
            let rest = vec![0u8; (2 * texels * texels) as usize];
            let made = |label| {
                let texture = target(device, texels, label);
                write_square(queue, &texture, texels, 2, &rest);
                texture
            };
            (made("snow press"), made("snow press previous"))
        };
        self.current_view = current.create_view(&wgpu::TextureViewDescriptor::default());
        self.refill_group = refill_group(device, &self.refill_layout, &self.uniforms, &previous);
        self.current = current;
        self.previous = previous;
        // At rest too, and no square until the next frame places one: what was written was the last buffer's, whose
        // square may be bigger than this buffer holds.
        self.trenches = TrenchBuffer::new(device, texels);
        self.trenches.place(queue, &PressUniforms::default(), trenches::NOWHERE);
        self.placed = Some((PressUniforms::default(), trenches::NOWHERE));
        self.written = PressUniforms::default();
        self.generation += 1;
    }

    /// Whether this frame draws the press ([`Self::record`]).
    pub(crate) fn draws(&self) -> bool {
        self.draws
    }

    /// The press's part of the trail's pass: the press copied aside, its refill over it, then what the refill left
    /// copied for the trenches (M6 V8b).
    pub(crate) fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        labels: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(pipeline) = self.pipeline.as_ref().filter(|_| self.draws) else { return };
        let texels = self.grid.texels;
        let size = wgpu::Extent3d { width: texels, height: texels, depth_or_array_layers: 1 };
        encoder.copy_texture_to_texture(self.current.as_image_copy(), self.previous.as_image_copy(), size);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: labels.then_some(LABEL),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &self.current_view,
                depth_slice: None,
                resolve_target: None,
                // Every texel is written.
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamps,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &self.refill_group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.trenches.record(encoder, &self.current);
    }

    pub(crate) fn stats(&self) -> SnowPressStats {
        self.stats
    }

    /// What the trenches read of the press as the work submitted left it, row by row. For tests.
    pub(crate) fn read_trenches(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Vec<u16>> {
        (self.grid.texels > 0).then(|| self.trenches.read(device, queue))
    }

    /// The press as the work submitted left it, texel by texel, row by row, and its side; none without a press.
    /// For tests.
    pub(crate) fn read(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Option<(u32, Vec<u16>)> {
        let side = self.grid.texels;
        if side == 0 {
            return None;
        }
        let row = (2 * side).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("snow press read back"),
            size: u64::from(row) * u64::from(side),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            self.current.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        buffer.slice(..).map_async(wgpu::MapMode::Read, |result| result.expect("the read back maps"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the read back completes");
        let bytes = buffer.slice(..).get_mapped_range().expect("the read back is mapped");
        let texels = bytes
            .chunks_exact(row as usize)
            .flat_map(|line| line[..(2 * side) as usize].as_chunks::<2>().0.iter().copied())
            .map(u16::from_le_bytes)
            .collect();
        Some((side, texels))
    }
}

impl std::fmt::Debug for SnowPress {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SnowPress").field("stats", &self.stats).finish_non_exhaustive()
    }
}

fn refill_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    uniforms: &wgpu::Buffer,
    previous: &wgpu::Texture,
) -> wgpu::BindGroup {
    let previous = previous.create_view(&wgpu::TextureViewDescriptor::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(LABEL),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&previous) },
        ],
    })
}

/// One of the press's two textures, `texels` a side.
fn target(device: &wgpu::Device, texels: u32, label: &str) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: texels, height: texels, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: PRESS_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

/// A 1 × 1 press at rest, which the field binds while there is no press: `R8Unorm`, which every device reads,
/// as a non-filtered float, as the press.
fn stand_in(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::Texture {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("snow press stand-in"),
        size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    write_square(queue, &texture, 1, 1, &[0]);
    texture
}

/// Writes `texels` (`bytes` each, row by row) over the whole of `texture`, `side` a side.
fn write_square(queue: &wgpu::Queue, texture: &wgpu::Texture, side: u32, bytes: u32, texels: &[u8]) {
    queue.write_texture(
        texture.as_image_copy(),
        texels,
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes * side), rows_per_image: None },
        wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A coarse press for the twin's walks: 128 texels over 32 m, 25 cm a texel.
    const GRID: GrassTrailSettings = GrassTrailSettings { texels: 128, extent: 32, near_bodies: 0 };

    fn body(x: f32, z: f32) -> CharacterBody {
        let base = Vec3::new(x, 0.0, z);
        CharacterBody::capsule(base, base + Vec3::Y * 1.4, 0.3)
    }

    /// The press on the CPU: `frames` drawn in turn, each `(time, eye, bodies, snowfall, lost)`, a frame that
    /// writes nothing leaving it as it was.
    struct Twin {
        frames: PressFrames,
        texels: Vec<u16>,
        drawn: u32,
    }

    impl Twin {
        fn new() -> Self {
            Self {
                frames: PressFrames::default(),
                texels: vec![0; (GRID.texels * GRID.texels) as usize],
                drawn: 0,
            }
        }

        fn frame(&mut self, time: f64, eye: Vec3, bodies: &[CharacterBody], snowfall: f32, lost: bool) {
            let frame = self.frames.frame(&GRID, time, eye, bodies, snowfall);
            if lost {
                self.frames.frame_lost();
                return;
            }
            if !frame.writes() {
                return;
            }
            self.drawn += 1;
            let n = GRID.texels;
            let last = std::mem::take(&mut self.texels);
            self.texels =
                (0..n * n).map(|i| press_texel(last[i as usize], [i % n, i / n], &frame.uniforms)).collect();
        }

        /// The units at ground point (x, z), with the eye at `eye`.
        fn at(&self, eye: Vec3, x: f32, z: f32) -> u16 {
            let origin = crate::grass_trail::origin(eye, &GRID);
            let size = GRID.texel_metres();
            let cell = [(x / size).floor() as i32, (z / size).floor() as i32];
            let texel = crate::grass_trail::texel_of(cell, origin, GRID.texels).expect("inside the square");
            self.texels[(texel[1] * GRID.texels + texel[0]) as usize]
        }
    }

    /// A walk east along z = 0 at 3 m/s, 60 frames a second, from x = -2 to 2, the eye standing still.
    fn walked() -> Twin {
        let mut twin = Twin::new();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        for step in 0..=80u32 {
            let x = -2.0 + 0.05 * step as f32;
            twin.frame(10.0 + f64::from(step) / 60.0, eye, &[body(x, 0.0)], 0.0, false);
        }
        twin
    }

    #[test]
    fn a_walk_presses_a_lane() {
        let twin = walked();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        // Along the lane, at 3 m/s: a push of 0.6 + 0.4 * 3 / 6 = 0.8, times 0.3 / 0.4 of the full press.
        let lane = (0.8 * 0.3 / FULL_PRESS_RADIUS * f32::from(PRESS_UNITS)) as u16;
        // The footprint softens from a quarter of its radius out, so the texel holding z = 0, whose centre is half a
        // texel off the lane's middle, holds the profile there.
        let off = 0.5 * GRID.texel_metres();
        let lane = (f32::from(lane) * (1.0 - smoothstep(0.25 * 0.3, 1.1 * 0.3, off))) as u16;
        for x in [-1.5, -0.5, 0.0, 0.7, 1.4] {
            let pressed = twin.at(eye, x, 0.0);
            assert!(pressed.abs_diff(lane) <= 2_000, "({x}, 0): {pressed} against {lane}");
        }
        // Beside it and before its start the snow is untouched.
        for (x, z) in [(0.0, 1.0), (0.0, -0.8), (-3.0, 0.0), (4.0, 0.0)] {
            assert_eq!(twin.at(eye, x, z), 0, "({x}, {z})");
        }
        // Standing still, a body presses less than walking, and more than nothing.
        let mut standing = Twin::new();
        standing.frame(1.0, eye, &[body(0.0, 0.0)], 0.0, false);
        standing.frame(1.0 + 1.0 / 60.0, eye, &[body(0.0, 0.0)], 0.0, false);
        let stood = standing.at(eye, 0.0, 0.0);
        assert!(stood > 0 && stood < lane, "{stood} against {lane}");
    }

    /// A frame prepared and lost leaves the press as if it had never been made: the walk with any one frame lost
    /// presses the same texels as the walk without that frame, with snow falling and the eye moving, and draws one
    /// frame fewer.
    #[test]
    fn a_lost_frame_changes_nothing() {
        let walk = |change: Option<(u32, bool)>| {
            let mut twin = Twin::new();
            for step in 0..=80u32 {
                let x = -2.0 + 0.05 * step as f32;
                let eye = Vec3::new(0.02 * step as f32, 1.6, -3.0);
                let lost = match change {
                    Some((at, lost)) if at == step => {
                        if !lost {
                            continue;
                        }
                        true
                    }
                    _ => false,
                };
                twin.frame(10.0 + f64::from(step) / 60.0, eye, &[body(x, 0.0)], 0.3, lost);
            }
            twin
        };
        for at in [0, 1, 17, 40, 79] {
            let lost = walk(Some((at, true)));
            let omitted = walk(Some((at, false)));
            assert!(lost.texels == omitted.texels, "frame {at} lost against left out");
            assert_eq!(lost.drawn, omitted.drawn, "frame {at}");
            assert_eq!(lost.drawn + 1, walk(None).drawn, "frame {at}");
        }
    }

    #[test]
    fn snowfall_fills_it_back_by_its_rate_at_any_frame_rate() {
        let eye = Vec3::new(0.0, 1.6, -3.0);
        // Half the heaviest snow fills a whole press back over 24 s: after 6 s a quarter of it, whatever the
        // frame rate, to the unit.
        let fill = |steps: [f64; 2], seconds: f64, snowfall: f32| {
            let mut twin = walked();
            let start = 10.0 + 80.0 / 60.0;
            let (mut time, mut frame) = (start, 0);
            while time < start + seconds - 1e-9 {
                time = (time + steps[frame % 2]).min(start + seconds);
                frame += 1;
                twin.frame(time, eye, &[], snowfall, false);
            }
            twin
        };
        let at_60 = fill([1.0 / 60.0; 2], 6.0, 0.5);
        let uneven = fill([1.0 / 47.0, 1.0 / 71.0], 6.0, 0.5);
        assert_eq!(at_60.texels, uneven.texels, "the fill holds at any frame rate");
        let before = walked().at(eye, 0.0, 0.0);
        let after = at_60.at(eye, 0.0, 0.0);
        let quarter = u16::MAX / 4;
        assert!((before - after).abs_diff(quarter) <= 1, "{before} to {after}");
        // All of it by 24 s; none while no snow falls, and nothing is drawn.
        assert!(fill([1.0 / 60.0; 2], 24.0, 0.5).texels.iter().all(|&texel| texel == 0));
        let still = fill([1.0 / 60.0; 2], 6.0, 0.0);
        assert_eq!(still.texels, walked().texels);
        assert_eq!(still.drawn, walked().drawn, "a frame with no snow and no body draws nothing");
    }

    #[test]
    fn a_texel_the_camera_brought_in_starts_at_rest() {
        let mut twin = walked();
        let eye = Vec3::new(0.0, 1.6, -3.0);
        assert!(twin.at(eye, -1.5, 0.0) > 0);
        // The eye moves 15 m east: the square now runs from x = -1 to 31, so the lane's west end leaves it, and the
        // texel that held -1.5 holds 30.5, brought in untouched; the rest of the lane is where it was.
        let moved = Vec3::new(15.0, 1.6, -3.0);
        let next = 10.0 + 81.0 / 60.0;
        twin.frame(next, moved, &[], 0.0, false);
        assert_eq!(twin.at(moved, 30.5, 0.0), 0);
        assert_eq!(
            twin.at(moved, 1.0, 0.0),
            walked().at(eye, 1.0, 0.0),
            "the lane inside both squares stays"
        );
        assert!(twin.at(moved, 1.0, 0.0) > 0);
        let still = twin.frames.frame(&GRID, next + 1.0 / 60.0, moved, &[], 0.0);
        assert_eq!(still.brought_in, 0, "a still eye brings nothing in");
        assert!(!still.writes());
    }

    #[test]
    fn heavier_and_faster_bodies_press_deeper_and_the_air_presses_nothing() {
        let eye = Vec3::ZERO;
        let mut frames = PressFrames::default();
        let big = |x: f32| CharacterBody::capsule(Vec3::new(x, 0.0, 2.0), Vec3::new(x, 2.0, 2.0), 0.8);
        frames.frame(&GRID, 0.0, eye, &[body(0.0, 0.0), big(3.0)], 0.0);
        let frame = frames.frame(&GRID, 0.1, eye, &[body(0.6, 0.0), big(3.0)], 0.0).uniforms;
        let depth =
            |x: f32| frame.bodies.iter().find(|b| (b.base[0] - x).abs() < 1e-3).expect("a body").motion[2];
        // The walker, at 6 m/s, pushes fully: 0.3 / 0.4 deep. The big body standing: 0.6 * 0.8 / 0.4, capped at 1.
        assert!((depth(0.6) - 0.75).abs() < 1e-5, "{frame:?}");
        assert_eq!(depth(3.0), 1.0);
        // Falling from 3 m presses nothing until it lands.
        let mut frames = PressFrames::default();
        let at = |y: f32| CharacterBody::capsule(Vec3::new(0.0, y, 0.0), Vec3::new(0.0, y + 1.4, 0.0), 0.3);
        frames.frame(&GRID, 0.0, eye, &[at(3.0)], 0.0);
        assert_eq!(frames.frame(&GRID, 0.1, eye, &[at(2.4)], 0.0).uniforms.counts[1], 0);
        let landed = frames.frame(&GRID, 0.2, eye, &[at(2.4)], 0.0).uniforms;
        assert_eq!((landed.counts[1], landed.bodies[0].motion[2]), (1, 1.0));
    }

    #[test]
    fn snowfall_is_the_snow_layers_density() {
        use sapphire_look::Precipitation;
        let mut frame = PrecipitationFrame::default();
        assert_eq!(snowfall(&frame), 0.0);
        let layer = |kind, density| Some(Precipitation { kind, density, size: 1.0, speed: 1.0 });
        frame.layers[0] = layer(PrecipitationKind::Rain, 0.8);
        assert_eq!(snowfall(&frame), 0.0, "rain fills nothing");
        frame.layers[1] = layer(PrecipitationKind::Snow, 0.4);
        assert_eq!(snowfall(&frame), 0.4);
        frame.layers[0] = layer(PrecipitationKind::Snow, 0.9);
        assert_eq!(snowfall(&frame), 1.0);
    }

    #[test]
    fn settings_validate_and_size_the_press() {
        let desktop = SnowPressSettings::default();
        assert!(desktop.validate().is_ok());
        assert_eq!(
            desktop.bytes(),
            1536 * 1024 + 512,
            "two R16 targets of 512² and the trenches' copy after its header"
        );
        assert_eq!(SnowPressSettings { texels: 256, relief: 1 }.bytes(), 384 * 1024 + 512);
        assert_eq!(SnowPressSettings::OFF.bytes(), 0);
        assert!(SnowPressSettings { texels: 300, ..desktop }.validate().is_err());
        assert!(
            SnowPressSettings { texels: 64, ..desktop }.validate().is_err(),
            "a row under a copy's 256 bytes"
        );
        assert!(SnowPressSettings { relief: 5, ..desktop }.validate().is_err());
        assert_eq!(desktop.trench_constant(), Some((trenches::CONSTANT, 5.0)));
        assert_eq!(SnowPressSettings::OFF.trench_constant(), None);
        let grid = desktop.grid(&GrassTrailSettings::default());
        assert_eq!((grid.texels, grid.extent, grid.texel_metres()), (512, 32, 0.0625));
    }
}
