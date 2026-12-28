//! The frame's stateless particles (M6 N8b, spec §5.16; m6-plan §3 "Particles: two worlds and a stateless path"):
//! [`VfxFrame::stateless`](sapphire_look::VfxFrame), each a playing copy of one of the frame's stateless emitters,
//! whose particles are closed-form functions of the instance's seed and age (`sapphire_look::vfx::stateless`).
//! `shaders/vfx_stateless.wgsl` evaluates `procedural_particles.wgsl`'s `stateless_particle` in its vertex stage and
//! draws every particle as a quad, shaded by `vfx.wgsl`'s own fragment stages: its shapes, and through the textured
//! variant a library's painted sheets (M6 N4b), each particle's frame by its own age. A family of its own
//! ([`PipelineFamily::StatelessEffects`]): its buffers, uniforms, shapes' map and two pipelines, a sprite's and its
//! sheet variant, built only where a load's library has stateless emitters
//! ([`PipelineInventory::stateless_effects`](crate::PipelineInventory)), or by the first frame with an instance.
//!
//! - **One draw, no compute, no indirect draw:** the drawn instances' slots lie one after another, each instance's
//!   from where the last's end, and one instanced draw of four vertices a slot covers them all; a vertex finds its
//!   instance by halving the drawn instances by where their slots start. A slot whose particle isn't alive at the
//!   instance's age (not yet born, lived out, past its emitter's slots or left out by the cap) collapses to a quad of
//!   no area off the screen. So the iOS Simulator, which has no indirect draws, draws it as any device does, and a
//!   frame at any rate shows each particle where its age puts it.
//! - **Where they draw:** where the frame's other effects draw (the parent module's docs), after them all: after the
//!   resolve under temporal AA, testing depth by hand and fading into what's behind, else at the end of the main pass
//!   against its depth. They take the sprites' blend and write no depth.
//! - **Order:** whole instances back to front by their distance from the eye (a wrapping emitter's from its box's
//!   centre, the camera for motes); within an instance, slot by slot. Particles of one instance aren't sorted: no
//!   frame keeps them, and a stateless emitter's particles are motes, drops and sparks, light over what's behind.
//! - **Scene colour's alpha:** they draw no mask (post's character mask, the parent module's docs), so a mote over a
//!   character blooms as the character does: two pipelines, not four.
//! - **The cap** is the tier's particles drawn (`tiers.ron`'s `stateless_particles`: 24,000, 16,000, 6,000 and
//!   3,000), and at most [`MAX_DRAWN_INSTANCES`] instances: the nearest instances take their slots first, so past it
//!   the farthest instances' slots are left out, an instance's last slots first, counted
//!   ([`VfxRenderStats::stateless_particles_left_out`](super::VfxRenderStats)). Nothing reallocates within a frame:
//!   a buffer grows only between them, as the sprites' do.
//! - **Levels by distance** (M6 N10) are the effects world's: an instance whose effect is thinned draws every second
//!   of its emitter's slots (`StatelessInstance::stride`), taking a slot of the draw for each it keeps, so the cap
//!   counts what it draws; one whose effect is stopped isn't written.
//! - **Painted sheets:** an emitter whose sheet names the frame's stateless atlas (the lowest of those the selected
//!   emitters name that is resident and holds the sheet's frames) shows its frames through the sheet variant; with
//!   none, the plain one draws every particle as its shape. Another atlas's sheet shows its shape.

use bytemuck::{Pod, Zeroable};
use sapphire_look::vfx::stateless::{StatelessEmitter, StatelessInstance};
use sapphire_look::{VfxAtlasId, VfxSheet, VfxSheetTiming, VfxStatelessEmitter};
use sapphire_rhi::wgpu;

use super::atlas::Atlases;
use super::{COLOR_BLEND, FogConstants, GpuVfxUniforms, SHEET, SHEET_LAYER_SHIFT, VfxMaker};
use crate::CameraData;
use crate::bind_cache::CachedBindGroup;
use crate::buffer::{self, GrowableBuffer};
use crate::counts::PassCounts;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{DEPTH_FORMAT, SCENE_COLOR_FORMAT};
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};

/// The most instances a frame draws: what the vertex stage's search finds a slot's instance among
/// (`STATELESS_SEARCH_STEPS` halvings in `vfx_stateless.wgsl`). Both worlds' caps together are under it (M6 N8b's
/// 128 and 64 on Desktop-High); past it the farthest are left out, counted.
pub(crate) const MAX_DRAWN_INSTANCES: usize = 256;

/// The most particles a frame draws until the renderer's settings say (Desktop-High's, `tiers.ron`).
pub(crate) const DEFAULT_PARTICLES: u32 = 24_000;

/// `vfx.wgsl`'s constant, which the program includes: the pipeline draws over the resolved frame.
const AFTER_RESOLVE_CONSTANT: &str = "VFX_AFTER_RESOLVE";

/// What each buffer holds when first made: a zone's ambience, so few frames grow them.
const INITIAL_EMITTERS: u64 = 8;
const INITIAL_INSTANCES: u64 = 32;

/// `GpuStatelessLook::timing`'s codes (WGSL `STATELESS_SHEET_*`).
const SHEET_LIFE: u32 = 0;
const SHEET_HELD: u32 = 1;
const SHEET_LOOPED: u32 = 2;

/// What an emitter's particles show beyond its closed form (`StatelessLook` in `vfx_stateless.wgsl`): its painted
/// sheet, where the frame's atlas holds it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuStatelessLook {
    /// `SHEET`, `COVERAGE_IN_ALPHA` and the sheet's first layer above `SHEET_LAYER_SHIFT`, as a painted sprite's
    /// flags; 0 shows the emitter's shape.
    sheet: u32,
    frames: u32,
    timing: u32,
    rate: f32,
}

impl GpuStatelessLook {
    /// `sheet`'s frames in `atlas`, coverage in alpha if `coverage_in_alpha` (ASTC's).
    fn painted(sheet: &VfxSheet, coverage_in_alpha: bool) -> Self {
        let (timing, rate) = match sheet.timing {
            VfxSheetTiming::Life => (SHEET_LIFE, 0.0),
            VfxSheetTiming::PerSecond { rate, looped } => {
                (if looped { SHEET_LOOPED } else { SHEET_HELD }, if rate.is_finite() { rate } else { 0.0 })
            }
        };
        let alpha = if coverage_in_alpha { super::COVERAGE_IN_ALPHA } else { 0 };
        Self {
            sheet: SHEET | alpha | sheet.first_layer << SHEET_LAYER_SHIFT,
            frames: sheet.frames.max(1),
            timing,
            rate,
        }
    }
}

/// `StatelessUniforms` in `vfx_stateless.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GpuStatelessUniforms {
    instances: u32,
    /// 1 where the frame draws through the sheet variant: the plain one reads no look.
    sheets: u32,
    padding: [u32; 2],
}

/// What the frame's stateless particles drew and left out (rule R9; [`VfxRenderStats`](super::VfxRenderStats)).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StatelessCounts {
    /// Instances drawn.
    pub instances: u32,
    /// Instances left out whole by the cap: the farthest, past the tier's particles or [`MAX_DRAWN_INSTANCES`].
    pub left_out: u32,
    /// Instances left out because they weren't finite or named no emitter of the frame's table.
    pub rejected: u32,
    /// Slots drawn: the one draw's instances, every particle that can live, alive this frame or not.
    pub particles: u32,
    /// Slots left out by the cap.
    pub particles_left_out: u32,
    /// Emitters whose particles show a painted sheet.
    pub painted: u32,
    /// Bytes of emitters, looks and instances the frame uploads.
    pub bytes: u64,
}

/// What the pipelines are built with: fixed for a renderer's life.
#[derive(Clone, Debug)]
pub(super) struct StatelessBuilder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    /// The sheet variant's: group 3 with the atlas.
    sheet_layout: wgpu::PipelineLayout,
    samples: u32,
    depth_format: wgpu::TextureFormat,
    after_resolve: bool,
    /// The fog's constants its pipelines take (M6 V17), as the sprites'.
    fog: FogConstants,
    builds: PipelineBuilds,
}

impl StatelessBuilder {
    /// The sprite pipeline, or with `sheets` its sheet variant: over the resolved frame if effects draw after the
    /// resolve (one sample, no depth), otherwise in the main pass, at its sample count against its depth.
    fn build(&self, module: &wgpu::ShaderModule, sheets: bool) -> wgpu::RenderPipeline {
        let resolve = (AFTER_RESOLVE_CONSTANT, if self.after_resolve { 1.0 } else { 0.0 });
        let constants: Vec<(&str, f64)> = std::iter::once(resolve).chain(self.fog.iter().copied()).collect();
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        let (label, fragment, layout) = if sheets {
            ("vfx stateless sheets", "fs_vfx_sheet", &self.sheet_layout)
        } else {
            ("vfx stateless", "fs_vfx", &self.layout)
        };
        let depth = (!self.after_resolve).then(|| wgpu::DepthStencilState {
            format: self.depth_format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(),
            bias: Default::default(),
        });
        let samples = if self.after_resolve { 1 } else { self.samples };
        self.builds.render(
            &self.device,
            PipelineFamily::StatelessEffects,
            &wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_vfx_stateless"),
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
                        blend: Some(COLOR_BLEND),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

/// The pipelines built so far, and the module later ones come from.
#[derive(Clone, Debug)]
pub(crate) struct StatelessPipelines {
    module: wgpu::ShaderModule,
    plain: Option<wgpu::RenderPipeline>,
    sheets: Option<wgpu::RenderPipeline>,
}

impl StatelessPipelines {
    fn new(module: wgpu::ShaderModule) -> Self {
        Self { module, plain: None, sheets: None }
    }

    pub(super) fn count(&self) -> u32 {
        u32::from(self.plain.is_some()) + u32::from(self.sheets.is_some())
    }

    fn holds(&self, sheets: bool) -> bool {
        self.plain.is_some() && (!sheets || self.sheets.is_some())
    }

    /// Drops its pipelines and returns whether each was built, the sprite one and its sheet variant.
    fn drop_built(&mut self) -> (bool, bool) {
        (self.plain.take().is_some(), self.sheets.take().is_some())
    }

    /// As the sprites' `refog` (M6 V17).
    fn refog(&mut self, builder: &StatelessBuilder, ahead: Option<Self>, on: BuildOn) {
        let built = self.drop_built();
        if let Some(ahead) = ahead {
            self.adopt(ahead);
        }
        self.build_missing(builder, built, on);
    }

    /// Builds the sprite pipeline with `plain` and its sheet variant with `sheets`, unless built, where `on` says.
    fn build_missing(&mut self, builder: &StatelessBuilder, (plain, sheets): (bool, bool), on: BuildOn) {
        let missing: Vec<bool> =
            [(false, plain && self.plain.is_none()), (true, sheets && self.sheets.is_none())]
                .into_iter()
                .filter_map(|(variant, missing)| missing.then_some(variant))
                .collect();
        if missing.is_empty() {
            return;
        }
        let module = &self.module;
        let builds = missing.iter().map(|&sheets| move || builder.build(module, sheets)).collect();
        for (sheets, pipeline) in missing.into_iter().zip(on.run(builds)) {
            *(if sheets { &mut self.sheets } else { &mut self.plain }) = Some(pipeline);
        }
    }

    /// Takes `warmed`'s pipelines where its own are missing.
    fn adopt(&mut self, warmed: Self) {
        self.plain = self.plain.take().or(warmed.plain);
        self.sheets = self.sheets.take().or(warmed.sheets);
    }
}

/// Groups 2 and 3's layouts, and group 3's for the sheet variant.
#[derive(Debug)]
struct StatelessLayouts {
    buffers: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
    sheet_textures: wgpu::BindGroupLayout,
}

fn layouts(device: &wgpu::Device) -> StatelessLayouts {
    use wgpu::ShaderStages as S;
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
    let buffer = |ty, size: usize| wgpu::BindingType::Buffer {
        ty,
        has_dynamic_offset: false,
        min_binding_size: wgpu::BufferSize::new(size as u64),
    };
    let storage = wgpu::BufferBindingType::Storage { read_only: true };
    let uniform = wgpu::BufferBindingType::Uniform;
    // At `vfx.wgsl`'s bindings 2 and 3, its uniforms and sampler, which its fragment stages read; the vertex stage's
    // storage buffers after them (the fragment stage has none to spare, `frame.wgsl`).
    let buffers = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx stateless buffers"),
        entries: &[
            entry(2, S::VERTEX_FRAGMENT, buffer(uniform, size_of::<GpuVfxUniforms>())),
            entry(3, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
            entry(4, S::VERTEX, buffer(storage, size_of::<StatelessEmitter>())),
            entry(5, S::VERTEX, buffer(storage, size_of::<GpuStatelessLook>())),
            entry(6, S::VERTEX, buffer(storage, size_of::<StatelessInstance>())),
            entry(7, S::VERTEX, buffer(uniform, size_of::<GpuStatelessUniforms>())),
        ],
    });
    let (textures, sheet_textures) = super::texture_layouts(device);
    StatelessLayouts { buffers, textures, sheet_textures }
}

fn builder(maker: &VfxMaker) -> (StatelessBuilder, StatelessLayouts) {
    let device = &maker.device;
    let layouts = layouts(device);
    let layout_of = |label, textures| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[
                Some(&maker.frame_layout),
                Some(&maker.view_layout),
                Some(&layouts.buffers),
                Some(textures),
            ],
            immediate_size: 0,
        })
    };
    let builder = StatelessBuilder {
        device: device.clone(),
        layout: layout_of("vfx stateless", &layouts.textures),
        sheet_layout: layout_of("vfx stateless sheets", &layouts.sheet_textures),
        samples: maker.samples,
        depth_format: maker.depth_format,
        after_resolve: maker.after_resolve,
        fog: maker.fog.clone(),
        builds: maker.builds.clone(),
    };
    (builder, layouts)
}

/// What a warm-up made of the first stateless frame: all of it, or the pipelines missing.
#[derive(Debug)]
pub(crate) enum WarmedStateless {
    Made(Box<StatelessGpu>),
    Pipelines(StatelessPipelines),
}

impl WarmedStateless {
    pub(super) fn pipelines(self) -> StatelessPipelines {
        match self {
            Self::Made(made) => made.pipelines,
            Self::Pipelines(pipelines) => pipelines,
        }
    }
}

/// Everything the stateless particles make when they're first drawn.
#[derive(Debug)]
pub(crate) struct StatelessGpu {
    builder: StatelessBuilder,
    pipelines: StatelessPipelines,
    emitters: GrowableBuffer,
    looks: GrowableBuffer,
    instances: GrowableBuffer,
    uniforms: wgpu::Buffer,
    counts: wgpu::Buffer,
    sampler: wgpu::Sampler,
    buffers_layout: wgpu::BindGroupLayout,
    /// Group 2, made again when a buffer grows.
    buffers_group: wgpu::BindGroup,
    textures_layout: wgpu::BindGroupLayout,
    /// The shapes' map, shared with sprites if present.
    map: wgpu::TextureView,
    /// Group 3 with a 1×1 depth stand-in nothing reads: the main pass's draw.
    stand_in: wgpu::TextureView,
    main_group: wgpu::BindGroup,
    /// Group 3 with the scene prepass's depth, the history pair's two.
    depth_groups: CachedBindGroup<3>,
    /// The sheet variant's group 3, with the atlas the frame draws through: made when a frame first draws a sheet
    /// and again when its atlas changes.
    sheet_textures_layout: wgpu::BindGroupLayout,
    sheet_main_groups: CachedBindGroup<3>,
    sheet_depth_groups: CachedBindGroup<3>,
}

impl StatelessGpu {
    fn new(
        maker: &VfxMaker,
        queue: &wgpu::Queue,
        builder: StatelessBuilder,
        pipelines: StatelessPipelines,
        layouts: StatelessLayouts,
    ) -> Self {
        let device = &maker.device;
        let limit = device.limits().max_storage_buffer_binding_size;
        let storage = |label, items: u64, size: usize| {
            GrowableBuffer::new(device, label, wgpu::BufferUsages::STORAGE, items * size as u64, limit)
        };
        let emitters = storage("vfx stateless emitters", INITIAL_EMITTERS, size_of::<StatelessEmitter>());
        let looks = storage("vfx stateless looks", INITIAL_EMITTERS, size_of::<GpuStatelessLook>());
        let instances = storage("vfx stateless instances", INITIAL_INSTANCES, size_of::<StatelessInstance>());
        let uniform = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let uniforms = uniform("vfx stateless uniforms", size_of::<GpuVfxUniforms>());
        let counts = uniform("vfx stateless counts", size_of::<GpuStatelessUniforms>());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx stateless shapes"),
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
                label: Some("vfx stateless depth stand-in"),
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
            label: Some("vfx stateless textures"),
            layout: &layouts.textures,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&map) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&stand_in) },
            ],
        });
        let mut gpu = Self {
            builder,
            pipelines,
            emitters,
            looks,
            instances,
            uniforms,
            counts,
            sampler,
            buffers_group: main_group.clone(),
            buffers_layout: layouts.buffers,
            textures_layout: layouts.textures,
            map,
            stand_in,
            main_group,
            depth_groups: CachedBindGroup::default(),
            sheet_textures_layout: layouts.sheet_textures,
            sheet_main_groups: CachedBindGroup::default(),
            sheet_depth_groups: CachedBindGroup::default(),
        };
        gpu.buffers_group = gpu.make_buffers_group(device);
        gpu
    }

    fn make_buffers_group(&self, device: &wgpu::Device) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx stateless buffers"),
            layout: &self.buffers_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 2, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 4, resource: self.emitters.buffer().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 5, resource: self.looks.buffer().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: self.instances.buffer().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: self.counts.as_entire_binding() },
            ],
        })
    }
}

/// The frame's stateless particles' share of the effects ([`super::Vfx`] holds it, and what it needs to make its
/// parts).
#[derive(Debug, Default)]
pub(crate) struct VfxStateless {
    gpu: Option<Box<StatelessGpu>>,
    /// The frame's emitters, their looks, and its drawn instances back to front, each with its slots' range.
    indices: Vec<u32>,
    emitters: Vec<StatelessEmitter>,
    looks: Vec<GpuStatelessLook>,
    instances: Vec<StatelessInstance>,
    /// The instances by their distance from the eye, and how many slots each takes, kept so a warm frame
    /// allocates nothing.
    order: Vec<(f32, u32)>,
    taken: Vec<(u32, u32)>,
    /// The atlas this frame's painted emitters draw through.
    atlas: Option<VfxAtlasId>,
    counts: StatelessCounts,
    /// The share of the frame the drawn particles shade (M6 Z3, the `pixels` module), which the record turns into
    /// [`VfxRenderStats::stateless_pixels`](super::VfxRenderStats::stateless_pixels).
    share: f64,
}

impl VfxStateless {
    /// Makes what the first instance needs, and builds its pipeline (with `sheets` its sheet variant too) unless
    /// built.
    pub(super) fn build(
        &mut self,
        maker: &VfxMaker,
        queue: &wgpu::Queue,
        sources: &ShaderSources,
        sheets: bool,
        on: BuildOn,
    ) {
        if self.gpu.is_none() {
            let (builder, layouts) = builder(maker);
            let module = shaders::module(&maker.device, Program::VfxStateless, sources);
            let pipelines = StatelessPipelines::new(module);
            self.gpu = Some(Box::new(StatelessGpu::new(maker, queue, builder, pipelines, layouts)));
        }
        let gpu = self.gpu.as_mut().expect("made above");
        gpu.pipelines.build_missing(&gpu.builder, (true, sheets), on);
    }

    /// Whether an instance or a load made its part.
    pub(super) fn made(&self) -> bool {
        self.gpu.is_some()
    }

    /// Takes the fog's constants (M6 V17), building its pipelines again: `ahead`'s, and the rest where `on` says.
    pub(super) fn refog(&mut self, fog: &FogConstants, ahead: Option<StatelessPipelines>, on: BuildOn) {
        if let Some(gpu) = &mut self.gpu {
            gpu.builder.fog.clone_from(fog);
            gpu.pipelines.refog(&gpu.builder, ahead, on);
        }
    }

    /// Whether the sprite pipeline is built, and its sheet variant.
    pub(super) fn held(&self) -> Option<bool> {
        self.gpu
            .as_ref()
            .filter(|gpu| gpu.pipelines.plain.is_some())
            .map(|gpu| gpu.pipelines.sheets.is_some())
    }

    /// A warm-up's step: with the sheet variant or not (`sheets`), where the load wants stateless particles, and those
    /// built so far again where `maker`'s fog constants are new to them.
    pub(super) fn warm(
        &self,
        maker: VfxMaker,
        queue: &wgpu::Queue,
        sheets: Option<bool>,
        on: BuildOn,
    ) -> Option<Step<WarmedStateless>> {
        if let Some(gpu) = &self.gpu {
            let refog = gpu.builder.fog != maker.fog;
            if !refog && sheets.is_none_or(|sheets| gpu.pipelines.holds(sheets)) {
                return None;
            }
            let builder = StatelessBuilder { fog: maker.fog, ..gpu.builder.clone() };
            let mut pipelines = gpu.pipelines.clone();
            return Some(Box::new(move |_, _| {
                let built = if refog { pipelines.drop_built() } else { (false, false) };
                let wanted = (built.0 || sheets.is_some(), built.1 || sheets == Some(true));
                pipelines.build_missing(&builder, wanted, on);
                WarmedStateless::Pipelines(pipelines)
            }));
        }
        let (sheets, queue) = (sheets?, queue.clone());
        Some(Box::new(move |sources, _| {
            let (builder, layouts) = builder(&maker);
            let module = shaders::module(&maker.device, Program::VfxStateless, sources);
            let mut pipelines = StatelessPipelines::new(module);
            pipelines.build_missing(&builder, (true, sheets), on);
            WarmedStateless::Made(Box::new(StatelessGpu::new(&maker, &queue, builder, pipelines, layouts)))
        }))
    }

    pub(super) fn adopt(&mut self, warmed: WarmedStateless) {
        match (warmed, &mut self.gpu) {
            (WarmedStateless::Made(made), None) => self.gpu = Some(made),
            (warmed, Some(gpu)) => gpu.pipelines.adopt(warmed.pipelines()),
            (WarmedStateless::Pipelines(_), None) => {}
        }
    }

    pub(super) fn pipelines(&self) -> u32 {
        self.gpu.as_ref().map_or(0, |gpu| gpu.pipelines.count())
    }

    pub(super) fn rebuild(&self) -> Option<Step<StatelessPipelines>> {
        let gpu = self.gpu.as_ref()?;
        let builder = gpu.builder.clone();
        let (plain, sheets) = (gpu.pipelines.plain.is_some(), gpu.pipelines.sheets.is_some());
        Some(Box::new(move |sources, _cancel| {
            let module = shaders::module(&builder.device, Program::VfxStateless, sources);
            StatelessPipelines {
                plain: plain.then(|| builder.build(&module, false)),
                sheets: sheets.then(|| builder.build(&module, true)),
                module,
            }
        }))
    }

    pub(super) fn set_pipelines(&mut self, pipelines: StatelessPipelines) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.pipelines = pipelines;
        }
    }

    /// Drops what binds the last frame's depth and atlas: a frame with no stateless particle keeps no view alive.
    pub(super) fn forget_depth(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.depth_groups = CachedBindGroup::default();
            gpu.sheet_depth_groups = CachedBindGroup::default();
        }
    }

    /// Drops the groups that hold an atlas: one was let go.
    pub(super) fn forget_atlas(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.sheet_main_groups = CachedBindGroup::default();
            gpu.sheet_depth_groups = CachedBindGroup::default();
        }
        self.atlas = None;
    }

    /// Clears the last frame's instances and counts.
    pub(super) fn clear(&mut self) {
        self.indices.clear();
        self.emitters.clear();
        self.looks.clear();
        self.instances.clear();
        self.order.clear();
        self.taken.clear();
        self.atlas = None;
        self.counts = StatelessCounts::default();
        self.share = 0.0;
    }

    pub(super) fn counts(&self) -> StatelessCounts {
        self.counts
    }

    /// The share of the frame the drawn particles shade ([`Self::share`]'s field).
    pub(super) fn share(&self) -> f64 {
        self.share
    }

    /// A nonempty sheet whose last frame fits in its own atlas, including the packed layer limit.
    fn sheet_held(sheet: VfxSheet, atlases: &Atlases) -> bool {
        let Some(last) = sheet.frames.checked_sub(1).and_then(|n| sheet.first_layer.checked_add(n)) else {
            return false;
        };
        atlases.get(sheet.atlas).is_some_and(|atlas| atlas.holds(last))
    }

    /// The lowest atlas with a complete sheet among these emitters.
    pub(super) fn frame_atlas<'a>(
        emitters: impl IntoIterator<Item = &'a VfxStatelessEmitter>,
        atlases: &Atlases,
    ) -> Option<VfxAtlasId> {
        emitters
            .into_iter()
            .filter_map(|emitter| emitter.sheet)
            .filter(|&sheet| Self::sheet_held(sheet, atlases))
            .map(|sheet| sheet.atlas)
            .min()
    }

    /// Packs `emitters` and `instances` (the frame's, as the view test kept them) for the draw: the nearest instances
    /// first take their slots, up to `cap` particles and [`MAX_DRAWN_INSTANCES`] instances, and draw back to front,
    /// each from where the last one's slots end. Sizes the buffers; [`Self::build`] first.
    #[expect(clippy::too_many_arguments, reason = "the frame's lists, its view, its atlases and the GPU")]
    pub(super) fn prepare(
        &mut self,
        emitters: &[VfxStatelessEmitter],
        (instances, appended): (&[StatelessInstance], u32),
        camera: &CameraData,
        cap: u32,
        atlases: &Atlases,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) {
        self.clear();
        let Some(gpu) = self.gpu.as_mut() else { return };
        let distance_of = |instance: &StatelessInstance| {
            let emitter = emitters.get(instance.emitter() as usize)?;
            let place =
                if emitter.emitter.wrap().is_some() { instance.wrap_center() } else { instance.position() };
            Some(place.distance(camera.position))
        };
        for (index, instance) in instances.iter().enumerate() {
            if !instance.is_finite() {
                continue;
            }
            let Some(distance) = distance_of(instance) else { continue };
            if distance.is_finite() {
                self.order.push((distance, index as u32));
            }
        }
        self.counts.rejected = (instances.len() - self.order.len()) as u32;
        // An instance thinned by its effect's distance (M6 N10) takes a slot of the draw for each it keeps.
        let slots = |index: u32| {
            let instance = &instances[index as usize];
            instance.drawn_slots(emitters[instance.emitter() as usize].emitter.slots())
        };
        // Each selected instance adds at most one emitter and look. Bound all three bindings before reserving.
        let limit = gpu
            .emitters
            .max_items(size_of::<StatelessEmitter>() as u64)
            .min(gpu.looks.max_items(size_of::<GpuStatelessLook>() as u64))
            .min(gpu.instances.max_items(size_of::<StatelessInstance>() as u64))
            .min(MAX_DRAWN_INSTANCES as u64) as usize;
        (self.counts.left_out, self.counts.particles_left_out) =
            plan_slots(&mut self.order, appended, slots, (cap, limit), &mut self.taken);

        if self.taken.is_empty() {
            self.forget_depth();
            return;
        }

        // Preserve table order and share records between selected instances of the same emitter.
        self.indices.extend(self.taken.iter().map(|&(index, _)| instances[index as usize].emitter()));
        self.indices.sort_unstable();
        self.indices.dedup();
        let selected = self.indices.iter().map(|&index| &emitters[index as usize]);
        self.atlas = Self::frame_atlas(selected.clone(), atlases);
        let atlas = self.atlas.and_then(|id| atlases.get(id));
        self.emitters.extend(selected.clone().map(|emitter| emitter.emitter));
        self.looks.extend(selected.map(|emitter| {
            emitter
                .sheet
                .zip(atlas)
                .filter(|(sheet, atlas)| sheet.atlas == atlas.id && Self::sheet_held(*sheet, atlases))
                .map_or(GpuStatelessLook::default(), |(sheet, atlas)| {
                    GpuStatelessLook::painted(&sheet, atlas.coverage_in_alpha)
                })
        }));
        self.counts.painted = self.looks.iter().filter(|look| look.sheet != 0).count() as u32;

        // Back to front across both worlds, whichever took its slots first: the nearest draw last.
        let distance = |index: u32| distance_of(&instances[index as usize]).unwrap_or(f32::INFINITY);
        self.taken.sort_unstable_by(|a, b| distance(a.0).total_cmp(&distance(b.0)).then(a.0.cmp(&b.0)));
        let mut first = 0_u32;
        for &(index, take) in self.taken.iter().rev() {
            let instance = instances[index as usize];
            let compact = self.indices.binary_search(&instance.emitter()).expect("selected above");
            self.instances.push(instance.of_emitter(compact as u32).drawn_from(first, take));
            first += take;
        }
        self.counts.instances = self.instances.len() as u32;
        self.counts.particles = first;
        self.share = super::pixels::stateless_share(emitters, instances, &self.taken, camera);
        let bytes = |count: usize, size: usize| (count * size) as u64;
        let (emitter_bytes, look_bytes, instance_bytes) = (
            bytes(self.emitters.len(), size_of::<StatelessEmitter>()),
            bytes(self.looks.len(), size_of::<GpuStatelessLook>()),
            bytes(self.instances.len(), size_of::<StatelessInstance>()),
        );
        self.counts.bytes = emitter_bytes + look_bytes + instance_bytes;
        let grew = gpu.emitters.reserve(device, queue, emitter_bytes, 0)
            | gpu.looks.reserve(device, queue, look_bytes, 0)
            | gpu.instances.reserve(device, queue, instance_bytes, 0);
        if grew {
            gpu.buffers_group = gpu.make_buffers_group(device);
        }
    }

    /// This frame's upload and draws, `None` with nothing to draw or its pipeline not built. `output` is the
    /// target's size and `emissive` 1 / exposure.
    pub(super) fn split_for_record<'a>(
        &'a mut self,
        output: (u32, u32),
        emissive: f32,
        after_resolve: bool,
        atlases: &'a Atlases,
    ) -> Option<(StatelessUpload<'a>, StatelessDraws<'a>)> {
        if self.counts.particles == 0 {
            return None;
        }
        let gpu = self.gpu.as_mut()?;
        // A frame with a painted emitter draws through the sheet variant once it's built, else as shapes.
        let atlas = self.atlas.filter(|_| self.counts.painted > 0).and_then(|id| atlases.get(id));
        let sheets = atlas.zip(gpu.pipelines.sheets.as_ref());
        let pipeline = match sheets {
            Some((_, sheets)) => sheets,
            None => gpu.pipelines.plain.as_ref()?,
        };
        let uniforms = GpuVfxUniforms {
            target_size: [
                output.0 as f32,
                output.1 as f32,
                1.0 / output.0.max(1) as f32,
                1.0 / output.1.max(1) as f32,
            ],
            sprite_count: 0,
            emissive,
            padding: [0.0; 2],
        };
        let painted = sheets.is_some();
        let upload = StatelessUpload {
            uniforms,
            uniforms_buffer: &gpu.uniforms,
            counts: GpuStatelessUniforms {
                instances: self.instances.len() as u32,
                sheets: u32::from(painted),
                padding: [0; 2],
            },
            counts_buffer: &gpu.counts,
            emitters: &self.emitters,
            emitters_buffer: gpu.emitters.buffer(),
            looks: &self.looks,
            looks_buffer: gpu.looks.buffer(),
            instances: &self.instances,
            instances_buffer: gpu.instances.buffer(),
        };
        let device = &gpu.builder.device;
        let atlas_view = atlas.filter(|_| painted).map(|atlas| &atlas.view);
        let main = (!after_resolve).then(|| StatelessMain {
            pipeline,
            buffers: &gpu.buffers_group,
            textures: match atlas_view {
                Some(atlas) => gpu.sheet_main_groups.get(
                    device,
                    Some("vfx stateless sheet textures"),
                    &gpu.sheet_textures_layout,
                    &[&gpu.map, &gpu.stand_in, atlas],
                ),
                None => &gpu.main_group,
            },
            slots: self.counts.particles,
        });
        let after = after_resolve.then(|| StatelessAfter {
            pipeline,
            buffers: &gpu.buffers_group,
            textures_layout: if atlas_view.is_some() {
                &gpu.sheet_textures_layout
            } else {
                &gpu.textures_layout
            },
            map: &gpu.map,
            atlas: atlas_view,
            depth_groups: if atlas_view.is_some() {
                &mut gpu.sheet_depth_groups
            } else {
                &mut gpu.depth_groups
            },
            slots: self.counts.particles,
        });
        Some((upload, StatelessDraws { main, after }))
    }
}

/// The stateless particles' uploads.
#[derive(Debug)]
pub(crate) struct StatelessUpload<'a> {
    uniforms: GpuVfxUniforms,
    uniforms_buffer: &'a wgpu::Buffer,
    counts: GpuStatelessUniforms,
    counts_buffer: &'a wgpu::Buffer,
    emitters: &'a [StatelessEmitter],
    emitters_buffer: &'a wgpu::Buffer,
    looks: &'a [GpuStatelessLook],
    looks_buffer: &'a wgpu::Buffer,
    instances: &'a [StatelessInstance],
    instances_buffer: &'a wgpu::Buffer,
}

impl StatelessUpload<'_> {
    pub(super) fn write(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        buffer::stage(belt, encoder, self.uniforms_buffer, 0, bytemuck::bytes_of(&self.uniforms));
        buffer::stage(belt, encoder, self.counts_buffer, 0, bytemuck::bytes_of(&self.counts));
        buffer::stage(belt, encoder, self.emitters_buffer, 0, bytemuck::cast_slice(self.emitters));
        buffer::stage(belt, encoder, self.looks_buffer, 0, bytemuck::cast_slice(self.looks));
        buffer::stage(belt, encoder, self.instances_buffer, 0, bytemuck::cast_slice(self.instances));
    }
}

/// The stateless particles' draws: at the end of the main pass, or over temporal AA's resolve.
#[derive(Debug)]
pub(crate) struct StatelessDraws<'a> {
    pub(super) main: Option<StatelessMain<'a>>,
    pub(super) after: Option<StatelessAfter<'a>>,
}

/// What ends the main pass without temporal AA, after the other effects.
#[derive(Clone, Copy, Debug)]
pub(crate) struct StatelessMain<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    buffers: &'a wgpu::BindGroup,
    textures: &'a wgpu::BindGroup,
    slots: u32,
}

impl StatelessMain<'_> {
    /// Draws every drawn slot; groups 0 and 1 stay as they are. One call, two triangles a slot.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> PassCounts {
        draw(pass, self.pipeline, self.buffers, self.textures, self.slots)
    }
}

/// The frame's slot plan (M6 N8b): sorts `order` (each drawable instance's distance from the camera and its index)
/// combat's first, then the world's own (from index `appended`, where its instances start, after M6 Z3's review: the
/// world's wrapping motes stand at the camera, and would take the cap before combat's bursts), each nearest first, ties
/// by index, and gives each in turn its `slots` while the tier's `cap` lasts, the one that crosses it its first slots
/// alone, and none past the binding limit or [`MAX_DRAWN_INSTANCES`]. `taken` gets each drawn instance's index
/// and slots, in that order. Returns the instances and the slots left out. Allocates nothing once `taken` has
/// held as many (the sort is unstable, so it never allocates).
fn plan_slots(
    order: &mut [(f32, u32)],
    appended: u32,
    slots: impl Fn(u32) -> u32,
    (cap, limit): (u32, usize),
    taken: &mut Vec<(u32, u32)>,
) -> (u32, u32) {
    order.sort_unstable_by(|a, b| {
        (a.1 >= appended).cmp(&(b.1 >= appended)).then(a.0.total_cmp(&b.0)).then(a.1.cmp(&b.1))
    });
    let (mut room, mut left_out, mut slots_left_out) = (cap, 0, 0_u32);
    for &(_, index) in order.iter() {
        let slots = slots(index);
        let take = if taken.len() < limit { slots.min(room) } else { 0 };
        room -= take;
        slots_left_out = slots_left_out.saturating_add(slots - take);
        if take == 0 {
            left_out += 1;
        } else {
            taken.push((index, take));
        }
    }
    (left_out, slots_left_out)
}

/// What draws over temporal AA's resolve, its depth group made when the pass records.
#[derive(Debug)]
pub(crate) struct StatelessAfter<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    buffers: &'a wgpu::BindGroup,
    textures_layout: &'a wgpu::BindGroupLayout,
    map: &'a wgpu::TextureView,
    atlas: Option<&'a wgpu::TextureView>,
    depth_groups: &'a mut CachedBindGroup<3>,
    slots: u32,
}

impl StatelessAfter<'_> {
    /// Its draw over `depth`, the scene prepass's, made before the pass begins: its group made, or the last one's
    /// reused.
    pub(super) fn bind(
        &mut self,
        device: &wgpu::Device,
        label: Option<&str>,
        depth: &wgpu::TextureView,
    ) -> StatelessMain<'_> {
        let (with, without) = ([self.map, depth, self.atlas.unwrap_or(depth)], [self.map, depth]);
        let views: &[&wgpu::TextureView] = if self.atlas.is_some() { &with } else { &without };
        let textures = self.depth_groups.get(device, label, self.textures_layout, views);
        StatelessMain { pipeline: self.pipeline, buffers: self.buffers, textures, slots: self.slots }
    }
}

fn draw(
    pass: &mut wgpu::RenderPass<'_>,
    pipeline: &wgpu::RenderPipeline,
    buffers: &wgpu::BindGroup,
    textures: &wgpu::BindGroup,
    slots: u32,
) -> PassCounts {
    pass.set_pipeline(pipeline);
    pass.set_bind_group(2, buffers, &[]);
    pass.set_bind_group(3, textures, &[]);
    pass.draw(0..4, 0..slots);
    PassCounts::call(slots, 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Past the cap the farthest instances' slots are left out, the instance that crosses it keeping its first
    /// slots: three of twelve slots under thirty draw the nearer two whole and six of the farthest's, and under
    /// twelve the nearest alone, whatever order the frame wrote them in.
    #[test]
    fn the_nearest_instances_take_their_slots_first() {
        let plan = |cap: u32| {
            let mut order = vec![(30.0, 0), (6.0, 1), (12.0, 2)];
            let mut taken = Vec::new();
            let left_out = plan_slots(&mut order, u32::MAX, |_| 12, (cap, MAX_DRAWN_INSTANCES), &mut taken);
            (taken, left_out)
        };
        assert_eq!(plan(30), (vec![(1, 12), (2, 12), (0, 6)], (0, 6)));
        assert_eq!(plan(12), (vec![(1, 12)], (2, 24)));
        assert_eq!(plan(0), (vec![], (3, 36)));
        let mut order = [(30.0, 0), (6.0, 1), (12.0, 2)];
        let mut limited = Vec::new();
        assert_eq!(plan_slots(&mut order, u32::MAX, |_| 12, (36, 1), &mut limited), (2, 24));
        assert_eq!(limited, [(1, 12)]);
        // Ties go in the frame's order, and each instance's own slots count: the last takes the 15 left of 30.
        let mut order = vec![(5.0, 3), (5.0, 1), (2.0, 2)];
        let mut taken = Vec::new();
        assert_eq!(
            plan_slots(&mut order, u32::MAX, |index| index * 10, (45, MAX_DRAWN_INSTANCES), &mut taken),
            (0, 15)
        );
        assert_eq!(taken, [(2, 20), (1, 10), (3, 15)]);
    }

    /// After M6 Z3's review: a filled cap keeps combat's instances. The world's motes at the camera (0 m, index 1, the
    /// world's from index 1) and combat's burst 6 m off (index 0), under a cap that holds one: combat's draws; with one
    /// world (none appended), the nearest does.
    #[test]
    fn a_filled_cap_keeps_combats_instances() {
        let plan = |appended: u32| {
            let mut order = vec![(6.0, 0), (0.0, 1)];
            let mut taken = Vec::new();
            let left_out = plan_slots(&mut order, appended, |_| 12, (12, MAX_DRAWN_INSTANCES), &mut taken);
            (taken, left_out)
        };
        assert_eq!(plan(1), (vec![(0, 12)], (1, 12)));
        assert_eq!(plan(u32::MAX), (vec![(1, 12)], (1, 12)));
    }

    /// No more instances draw than the vertex stage's search covers, the rest left out whole.
    #[test]
    fn no_more_than_the_searched_instances_draw() {
        let count = MAX_DRAWN_INSTANCES as u32 + 4;
        let mut order: Vec<(f32, u32)> = (0..count).map(|index| (index as f32, index)).collect();
        let mut taken = Vec::new();
        assert_eq!(
            plan_slots(&mut order, u32::MAX, |_| 2, (u32::MAX, MAX_DRAWN_INSTANCES), &mut taken),
            (4, 8)
        );
        assert_eq!(taken.len(), MAX_DRAWN_INSTANCES);
        assert_eq!(taken.last(), Some(&(count - 5, 2)), "the farthest searched");
    }
}
