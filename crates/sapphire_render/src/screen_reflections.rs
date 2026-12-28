//! Screen-space reflections on the desktops (M6 W10, spec §5.12, "As built (M6 W10)"): what a probe can't show, a
//! character standing in a puddle, a lake mirroring its bank and whoever stands on it, a metal mirroring the
//! street, traced against the scene prepass's depth into the last resolved frame.
//!
//! # The frame
//!
//! - **The asks.** The scene prepass writes, beside the outline mask in its G (the mask's target is `Rg8Unorm` on
//!   a renderer that traces, one byte a pixel more, `R8Unorm` elsewhere), the roughness a surface may come to where
//!   it asks for a traced reflection (`REFLECTION_ASK`): the plain pipelines on a wet frame where a surface faces
//!   up, at a puddle's or a wet film's roughness (`reflection_ask` in prepass.wgsl); the characters' section where
//!   the character's material has a metal (a region whose reflection add reflects at its metallic) under the
//!   roughness the read takes, wet or dry (`character_reflection_ask`: by the material, since the section reads
//!   neither the vertex's region nor the layer mask), and so a prop's cut or two-sided anime character surface,
//!   whose pipelines draw nothing else. A prop's opaque one-sided one draws with the world's, so asks as they do.
//!   Outline hulls, foliage and terrain write 0.
//!   The environment's own metals never ask: the plain prepass reads no material, and stylized metals read their
//!   probe well (m6-plan W10's stated deviation).
//! - **Water** draws after the opaques, so isn't in the prepass. Its pixels ask by their rest surface: the cooked
//!   bodies drawn from above write their meshes' depth, unmoved by the waves, into a depth of their own
//!   ([`water::REST_PASS`](crate::water::REST_PASS), one vertex-only pipeline, before the march, at the march's
//!   size), and the sea's rest plane is its height, which the march meets the pixel's view ray with, out to its
//!   grid's horizon. Where either lies nearer than the prepass's depth and faces up as a puddle must to ask (the
//!   sea always; a lake or a river by the normal the march rebuilds from the rest depth at the pixel and its
//!   neighbours), the ray starts there about that normal. A fall's face, which faces the camera, starts nothing,
//!   whatever the prepass holds behind it.
//! - **The march** ([`PASS`], `screen_reflections.wgsl`): one compute pipeline, a pass between the scene prepass
//!   and the main pass, at half the scene's width and height on Desktop-High and a quarter on Desktop-Low
//!   ([`ScreenReflections`]), over the scene pixel at the centre of each of its pixels. A pixel that doesn't ask
//!   writes transparent black and leaves at once, so a tile where none asks costs a read and a write a pixel. A
//!   fixed count of steps along the ray's segment on the screen, each against the prepass's full-resolution depth
//!   with a thickness, then a binary refine (no Hi-Z chain: the kill line wants a cost that doesn't vary with the
//!   picture, and mirror-flat puddles and calm water need no cone). A hit reads temporal AA's history where its
//!   point was last frame, by the prepass's velocity there, stored premultiplied by its confidence.
//! - **Which frames trace:** those where anything asks: a wet frame, a frame where a water body draws its surface,
//!   and one whose main view draws a character material that asks, by the GPU's own rule (a region above the
//!   reflection add's gate under the roughness the read takes any of, `MaterialRecord::traced`): the draw list's
//!   rebuild keeps the slots of the instances drawn with one, and the frame asks the view cull whether it drew
//!   any. A rough metal, or a reflective character out of view, adds no pass. A frame where nothing asks adds no
//!   pass and draws to the byte as a renderer that doesn't trace (a surface whose read takes none of the trace,
//!   a rough metal's, multiplies what it reads by 0).
//! - **The reads** (`screen_reflection_over` in reflections.wgsl, under each family's `SCREEN_REFLECTIONS`): the
//!   environment's wet surfaces, water and the anime character's reflection add (its variants with the layers'
//!   code), on a renderer that traces, sample the result through group 0's binding 25 and mix it over their probe's,
//!   box-corrected probe's or sky's reflection by its confidence and their own roughness, the read moved by their
//!   shading normal's tilt from the mesh's (water's waves and ripples, the rain's rings, a wet film's normal map). A
//!   miss, a ray that leaves the screen and a hit whose last place was off it are 0 and keep that fallback; a hit
//!   fades out toward the screen's edges and the reach's end. Transparent surfaces of the
//!   environment and the characters (but an eye's layers), which the prepass leaves out, keep that fallback too:
//!   the trace at their pixels is of what's behind them. The insets, which draw other views through the same
//!   pipelines, bind a transparent stand-in.
//!
//! # Tiers
//!
//! `tiers.ron`'s `screen_reflections`: `Half` on Desktop-High (24 steps), `Quarter` on Desktop-Low (16), `Off`
//! on the phones, whose pipelines, targets and goldens stay as they were. Tracing needs temporal AA's history,
//! so a renderer without it, or with MetalFX in the resolve's place, traces nothing whatever its tier says
//! (`traces`). The dev sandbox's `--ssr on|off` overrides the tier.
//!
//! # What it can't do
//!
//! Nothing is reflected that the frame doesn't see, and the history is a frame old, so a hit on something that
//! moved shows where its pixels were reprojected to. The environment's metals keep their probe. Water's rays start
//! on the rest surface, so a wave's own face doesn't reflect what's in front of it, only the read wavers.
//!
//! # Counters (R9)
//!
//! [`ScreenReflectionStats`] in `RenderStats::screen_reflections`: whether the pass ran, the pixels it ran over
//! (each a pixel that may march) and its size; with the dev measurement switch
//! ([`RenderSettings::measure_pixels`](crate::RenderSettings::measure_pixels)) the pixels that marched, their hits
//! and their fallbacks, counted on the GPU by the counted pipeline and read back a few frames late.

use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::bind_cache::CachedBindGroup;
use crate::graph::{FrameGraph, TextureId};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::Layouts;
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};

/// The pass's name in the frame graph and its timings.
pub const PASS: &str = "screen reflections";

/// The scene prepass's outline mask on a renderer that traces reflections: R the outline mask's codes, G the
/// reflection ask (0 none, else a roughness).
pub(crate) const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg8Unorm;

/// The traced reflections: linear colour and the confidence in alpha.
pub(crate) const RESULT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Group 0's binding of the traced reflections in the world's frame group (`environment.wgsl`'s
/// `screen_reflections`).
pub(crate) const FRAME_BINDING: u32 = 25;

/// The march's square workgroups (`screen_reflections.wgsl`'s `REFLECTION_GROUP`).
const WORKGROUP: u32 = 8;

/// How far a ray reaches, metres: past a street's far side and a lake's far shore at the district's scale.
const REACH: f32 = 60.0;
/// A surface's thickness behind its depth at the camera, metres, and its growth per metre of distance: what a ray
/// passing behind it counts as a hit within.
const THICKNESS: (f32, f32) = (0.15, 0.02);
/// The share of the screen over which a hit fades out at its edges.
const EDGE_FADE: f32 = 0.08;

/// The pipelines' constants.
pub(crate) mod override_constant {
    /// The plain scene prepass writes the reflection ask (`prepass.wgsl`).
    pub const ASK: &str = "REFLECTION_ASK";
    /// It draws the anime characters' surfaces alone, the listed ones' among them (`prepass.wgsl`).
    pub const CHARACTERS_APART: &str = "CHARACTERS_APART";
    /// The environment's wet pipelines read the trace (`environment.wgsl`).
    pub const READ: &str = "SCREEN_REFLECTIONS";
    /// The march's steps (`screen_reflections.wgsl`).
    pub const STEPS: &str = "REFLECTION_STEPS";
}

/// The roughness over which a traced reflection fades out of a surface's read (`reflections.wgsl`'s
/// `SCREEN_REFLECTION_ROUGHNESS`): whole up to the first, none past the second.
pub const ROUGHNESS: [f32; 2] = [0.2, 0.35];

/// The counters' readbacks in flight at most; a frame finding none free goes uncounted.
const READBACKS: usize = 3;
/// A readback's states, as the `measure` module's.
const FREE: u8 = 0;
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;
/// The counted pipeline's counters: pixels marched, hits, fallbacks.
const COUNTERS: usize = 3;
const COUNTER_BYTES: u64 = (COUNTERS * size_of::<u32>()) as u64;

/// How screen-space reflections trace, if at all (M6 W10, [`RenderSettings::screen_reflections`]). Off, the
/// default, builds and dispatches nothing, and every pipeline is as it was without them.
///
/// [`RenderSettings::screen_reflections`]: crate::RenderSettings::screen_reflections
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum ScreenReflections {
    #[default]
    Off,
    /// Half the scene's width and height, 24 steps: Desktop-High's.
    Half,
    /// A quarter, 16 steps: Desktop-Low's.
    Quarter,
}

impl ScreenReflections {
    /// Whether it traces at all.
    pub const fn any(self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Scene pixels per traced pixel along each axis: `None` when off.
    pub const fn divisor(self) -> Option<u32> {
        match self {
            Self::Off => None,
            Self::Half => Some(2),
            Self::Quarter => Some(4),
        }
    }

    /// The traced reflections' size for a scene of `size`, rounded up, at least a pixel: `None` when off.
    pub fn size_for(self, (width, height): (u32, u32)) -> Option<(u32, u32)> {
        self.divisor().map(|divisor| (width.div_ceil(divisor).max(1), height.div_ceil(divisor).max(1)))
    }

    /// The march's steps along a ray.
    pub const fn steps(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Half => 24,
            Self::Quarter => 16,
        }
    }
}

/// Whether a renderer traces reflections: its setting asks, and temporal AA resolves, whose history the hits
/// read (none without it, and MetalFX keeps its own).
pub(crate) fn traces(setting: ScreenReflections, temporal_resolve: bool) -> bool {
    setting.any() && temporal_resolve
}

/// The scene prepass's outline mask target on a renderer that traces reflections if `traces`.
pub(crate) const fn mask_format(traces: bool) -> wgpu::TextureFormat {
    if traces { MASK_FORMAT } else { crate::pipelines::OUTLINES_FORMAT }
}

/// What the frame's trace did (R9, `RenderStats::screen_reflections`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenReflectionStats {
    /// The renderer traces reflections (its tier's setting and temporal AA's resolve).
    pub enabled: bool,
    /// The pass ran this frame: a frame where something asks (wet, water drawn, a reflective character) on a
    /// renderer that traces.
    pub ran: bool,
    /// The pixels it ran over, each of which marches where its scene pixel asks: 0 when it didn't run.
    pub pixels: u64,
    /// Its target's size.
    pub size: (u32, u32),
    /// The frame water's rest surfaces were drawn for it, the lakes' and rivers' or the sea's.
    pub water: bool,
    /// What the counted pipeline counted (the dev measurement switch alone): all zero elsewhere.
    pub counted: ScreenReflectionCounts,
}

/// What the counted pipeline counted in one frame (M6 W10, under
/// [`RenderSettings::measure_pixels`](crate::RenderSettings::measure_pixels)), read back a few frames late.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenReflectionCounts {
    /// The frame counted, numbered from 1 by the counter itself; 0 before any reading.
    pub frame: u64,
    /// The traced pixels that asked and marched.
    pub marched: u32,
    /// Of those, the ones whose ray hit (a confidence above 0) and the ones that fell back to the reader's own.
    pub hits: u32,
    pub fallbacks: u32,
}

/// What asks for a traced reflection on a frame, which [`ScreenReflectionPass::begin`] is told.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Asks {
    /// The frame is wet: up-facing surfaces ask.
    pub wet: bool,
    /// The main view draws a character material whose metal asks: a region above the reflection add's gate
    /// under the roughness the read takes any of.
    pub characters: bool,
    /// The cooked water bodies draw their surfaces: their rest depth is drawn for the march.
    pub water_meshes: bool,
    /// The sea draws its surface at this height, metres.
    pub sea: Option<f32>,
}

impl Asks {
    /// Whether anything asks, so the pass runs.
    pub(crate) fn any(self) -> bool {
        self.wet || self.characters || self.water_meshes || self.sea.is_some()
    }
}

/// `screen_reflections.wgsl`'s `ScreenReflectionUniforms`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct ScreenReflectionUniforms {
    /// xy: the target's size; zw: the scene's.
    sizes: [f32; 4],
    /// x: scene pixels per target pixel; y: 1 where the history is readable; z: the step jitter's turn.
    frame: [f32; 4],
    /// x: reach; y, z: thickness and its growth; w: the edge fade's width.
    march: [f32; 4],
    /// x: the sea's height; y: 1 where it draws; z: 1 where the rest depth is drawn; w: the sea's reach.
    water: [f32; 4],
}

/// The prepass's targets and temporal AA's history a frame's trace reads, in its graph.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TraceInputs {
    pub depth: TextureId,
    pub normals: TextureId,
    pub mask: TextureId,
    pub velocity: TextureId,
    pub history: TextureId,
    /// The lakes' and rivers' rest depth, where the frame draws it.
    pub water: Option<TextureId>,
}

/// The traced reflections, persistent at the trace's size, which group 0 binds.
#[derive(Debug)]
struct Traced {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
}

/// The march's pipeline, its layouts and its target (M6 W10): made only on a renderer that traces.
#[derive(Debug)]
pub(crate) struct ScreenReflectionPass {
    device: wgpu::Device,
    builds: PipelineBuilds,
    resolution: ScreenReflections,
    /// Group 2: the prepass's targets, the history and the target.
    inputs_layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: wgpu::ComputePipeline,
    uniform_buffer: wgpu::Buffer,
    /// Group 3: the uniforms and the history's sampler, and the counters where it counts.
    constants: wgpu::BindGroup,
    inputs: CachedBindGroup<7>,
    traced: Option<Traced>,
    /// The 1 × 1 rest depth a frame without lakes or rivers binds, at the far plane.
    no_water: wgpu::TextureView,
    uniforms: ScreenReflectionUniforms,
    frames: u32,
    stats: ScreenReflectionStats,
    /// The counters, where the dev measurement switch asks: its pipeline is the counted entry point's.
    counts: Option<Counts>,
    /// The slots of the instances whose character materials ask for a traced reflection, sorted, as the draw
    /// list's last rebuild said ([`Self::refill_metals`]).
    metals: Vec<u32>,
}

/// The counted pipeline's counters and their readbacks (a dev measurement's alone).
#[derive(Debug)]
struct Counts {
    buffer: wgpu::Buffer,
    readbacks: Vec<Readback>,
    /// The readback this frame copies into, if one was free.
    current: Option<usize>,
    frames: u64,
    latest: ScreenReflectionCounts,
}

#[derive(Debug)]
struct Readback {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    frame: u64,
}

/// Group 2's bindings, in [`ScreenReflectionPass::add`]'s order: depth, normals, mask, velocity, history, the rest
/// depth, the target.
const INPUT_BINDINGS: [u32; 7] = [3, 4, 5, 6, 7, 8, 9];

impl ScreenReflectionPass {
    /// The pass for `resolution` (not off), its pipeline built from `sources` now: the renderer is made on the
    /// warm-up pool, so it never builds on a frame. `counted` builds the counted entry point instead, with its
    /// counters (the dev measurement switch).
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
        (resolution, counted): (ScreenReflections, bool),
    ) -> Self {
        debug_assert!(resolution.any(), "made only where it traces");
        use wgpu::ShaderStages as S;
        let texture = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: S::COMPUTE,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let unfiltered = wgpu::TextureSampleType::Float { filterable: false };
        let inputs_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen reflection inputs"),
            entries: &[
                texture(3, wgpu::TextureSampleType::Depth),
                texture(4, unfiltered),
                texture(5, unfiltered),
                texture(6, unfiltered),
                texture(7, wgpu::TextureSampleType::Float { filterable: true }),
                texture(8, wgpu::TextureSampleType::Depth),
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: S::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: RESULT_FORMAT,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let buffer_entry = |binding, ty, size: u64| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: S::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size),
            },
            count: None,
        };
        let mut constant_entries = vec![
            buffer_entry(0, wgpu::BufferBindingType::Uniform, size_of::<ScreenReflectionUniforms>() as u64),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: S::COMPUTE,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        if counted {
            constant_entries.push(buffer_entry(
                2,
                wgpu::BufferBindingType::Storage { read_only: false },
                COUNTER_BYTES,
            ));
        }
        let constants_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen reflection constants"),
            entries: &constant_entries,
        });
        // Group 0 left out: the pass is a compute pass of its own, so no earlier pipeline's group there.
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(PASS),
            bind_group_layouts: &[None, Some(&layouts.view), Some(&inputs_layout), Some(&constants_layout)],
            immediate_size: 0,
        });
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen reflection uniforms"),
            size: size_of::<ScreenReflectionUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("screen reflection history"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let counts = counted.then(|| Counts {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screen reflection counts"),
                size: COUNTER_BYTES,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            readbacks: (0..READBACKS)
                .map(|_| Readback {
                    buffer: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("screen reflection counts readback"),
                        size: COUNTER_BYTES,
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    state: Arc::new(AtomicU8::new(FREE)),
                    frame: 0,
                })
                .collect(),
            current: None,
            frames: 0,
            latest: ScreenReflectionCounts::default(),
        });
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
        ];
        if let Some(counts) = &counts {
            entries.push(wgpu::BindGroupEntry { binding: 2, resource: counts.buffer.as_entire_binding() });
        }
        let constants = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen reflection constants"),
            layout: &constants_layout,
            entries: &entries,
        });
        let no_water = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no water rest depth"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::water::REST_DEPTH_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let module = shaders::module(device, Program::ScreenReflections, sources);
        let pipeline = build(device, builds, &module, &pipeline_layout, (resolution, counted));
        Self {
            device: device.clone(),
            builds: builds.clone(),
            resolution,
            inputs_layout,
            pipeline_layout,
            pipeline,
            uniform_buffer,
            constants,
            inputs: CachedBindGroup::default(),
            traced: None,
            no_water,
            uniforms: ScreenReflectionUniforms::default(),
            frames: 0,
            stats: ScreenReflectionStats { enabled: true, ..ScreenReflectionStats::default() },
            counts,
            metals: Vec::new(),
        }
    }

    /// Its pipeline again from other sources, off the frame thread
    /// ([`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources)).
    pub(crate) fn rebuild(&self) -> Step<wgpu::ComputePipeline> {
        let (device, builds, layout, resolution) =
            (self.device.clone(), self.builds.clone(), self.pipeline_layout.clone(), self.resolution);
        let counted = self.counts.is_some();
        Box::new(move |sources, _| {
            let module = shaders::module(&device, Program::ScreenReflections, sources);
            build(&device, &builds, &module, &layout, (resolution, counted))
        })
    }

    pub(crate) fn set_pipeline(&mut self, pipeline: wgpu::ComputePipeline) {
        self.pipeline = pipeline;
    }

    /// Makes its target fit a scene of `size`: returns whether it was made anew, so group 0 binds the new one.
    pub(crate) fn fit(&mut self, size: (u32, u32)) -> bool {
        let traced_size = self.resolution.size_for(size).expect("made only where it traces");
        if self.traced.as_ref().is_some_and(|traced| traced.size == traced_size) {
            return false;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("screen reflections"),
            size: wgpu::Extent3d { width: traced_size.0, height: traced_size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: RESULT_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.traced = Some(Traced { _texture: texture, view, size: traced_size });
        self.inputs = CachedBindGroup::default();
        true
    }

    /// Says which instances' character materials ask for a traced reflection, at the draw list's rebuild: `fill`
    /// pushes their slots, in any order and repeated, into the kept list, emptied first and refilled in place.
    pub(crate) fn refill_metals(&mut self, fill: impl FnOnce(&mut Vec<u32>)) {
        self.metals.clear();
        fill(&mut self.metals);
        self.metals.sort_unstable();
        self.metals.dedup();
    }

    /// Whether any instance's character material asks for a traced reflection.
    pub(crate) fn has_metals(&self) -> bool {
        !self.metals.is_empty()
    }

    /// Whether the main view draws any instance whose character material asks for a traced reflection this frame
    /// (`drawn`, the view cull's verdict for a slot): the CPU's side of `character_reflection_ask`, so a rough metal
    /// or a reflective character out of view adds no pass.
    pub(crate) fn metals_in_view(&self, drawn: impl Fn(u32) -> bool) -> bool {
        self.metals.iter().any(|&slot| drawn(slot))
    }

    /// Its target's size, as [`Self::fit`] last made it for the frame's scene: the water's rest depth is drawn at
    /// it.
    pub(crate) fn size(&self) -> (u32, u32) {
        self.traced.as_ref().map_or((1, 1), |traced| traced.size)
    }

    /// What group 0 binds: the target, once [`Self::fit`] made it.
    pub(crate) fn view(&self) -> Option<&wgpu::TextureView> {
        self.traced.as_ref().map(|traced| &traced.view)
    }

    /// At the start of a prepared frame: whether the frame before ran (`ran`), so a counters' readback it copied
    /// into is mapped, now that it was submitted.
    pub(crate) fn settle(&mut self, ran: bool) {
        let Some(counts) = &self.counts else { return };
        for readback in &counts.readbacks {
            if readback.state.load(Ordering::Acquire) != COPIED {
                continue;
            }
            if !ran {
                readback.state.store(FREE, Ordering::Release);
                continue;
            }
            readback.state.store(MAPPING, Ordering::Release);
            let state = Arc::clone(&readback.state);
            readback.buffer.map_async(wgpu::MapMode::Read, .., move |result| {
                // A failed map (device lost, buffer dropped) frees the readback with nothing read.
                state.store(if result.is_ok() { MAPPED } else { FREE }, Ordering::Release);
            });
        }
    }

    /// Starts a frame whose scene is `size` pixels: what asks (the pass runs where anything does) and whether the
    /// history is readable (`history`, false on a frame that dropped it), and the uniforms it uploads. Reads the
    /// counters' mapped readbacks and takes a free one for the frame, where it counts.
    pub(crate) fn begin(
        &mut self,
        size: (u32, u32),
        asks: Asks,
        history: bool,
    ) -> ScreenReflectionUniformsUpload {
        let traced = self.resolution.size_for(size).expect("made only where it traces");
        let divisor = self.resolution.divisor().expect("made only where it traces");
        let runs = asks.any();
        self.frames = self.frames.wrapping_add(1);
        let flag = |on: bool| f32::from(u8::from(on));
        self.uniforms = ScreenReflectionUniforms {
            sizes: [traced.0 as f32, traced.1 as f32, size.0 as f32, size.1 as f32],
            frame: [divisor as f32, flag(history), (self.frames % 64) as f32 / 64.0, 0.0],
            march: [REACH, THICKNESS.0, THICKNESS.1, EDGE_FADE],
            water: [
                asks.sea.unwrap_or(0.0),
                flag(asks.sea.is_some()),
                flag(asks.water_meshes),
                crate::water::SEA_HORIZON,
            ],
        };
        let counted = self.counts.as_mut().map_or_else(ScreenReflectionCounts::default, |counts| {
            counts.begin(runs);
            counts.latest
        });
        self.stats = ScreenReflectionStats {
            enabled: true,
            ran: runs,
            pixels: if runs { u64::from(traced.0) * u64::from(traced.1) } else { 0 },
            size: traced,
            water: runs && (asks.water_meshes || asks.sea.is_some()),
            counted,
        };
        ScreenReflectionUniformsUpload { uniforms: self.uniforms, buffer: self.uniform_buffer.clone() }
    }

    pub(crate) fn stats(&self) -> ScreenReflectionStats {
        self.stats
    }

    /// Adds the march to `graph`: a side effect, since its target is persistent, reading `inputs` (which makes
    /// the scene prepass run) and the main view through `view` (group 1, at offset 0). Add it after the
    /// prepasses and before the main pass, which reads what it writes.
    pub(crate) fn add<'a>(
        &'a mut self,
        graph: &mut FrameGraph<'a>,
        view: &'a wgpu::BindGroup,
        inputs: TraceInputs,
        labels: bool,
    ) {
        let TraceInputs { depth, normals, mask, velocity, history, water } = inputs;
        let Self {
            device, inputs_layout, pipeline, constants, inputs: cache, traced, no_water, counts, ..
        } = self;
        let Some(traced) = traced.as_ref() else { return };
        let groups = (traced.size.0.div_ceil(WORKGROUP), traced.size.1.div_ceil(WORKGROUP));
        // The counters, cleared before the march and copied out after it, where a readback was free.
        let counted = counts
            .as_ref()
            .and_then(|counts| counts.current.map(|index| (&counts.buffer, &counts.readbacks[index])));
        let mut pass = graph.add_pass(PASS).side_effect().read(depth).read(normals).read(mask).read(velocity);
        pass = pass.read(history);
        if let Some(water) = water {
            pass = pass.read(water);
        }
        pass.record(move |ctx| {
            let views = [
                ctx.view(depth),
                ctx.view(normals),
                ctx.view(mask),
                ctx.view(velocity),
                ctx.view(history),
                water.map_or(&*no_water, |water| ctx.view(water)),
                &traced.view,
            ];
            let group = cache.get_at(
                device,
                labels.then_some("screen reflection inputs"),
                inputs_layout,
                &views,
                &INPUT_BINDINGS,
            );
            if let Some((buffer, _)) = counted {
                ctx.encoder.clear_buffer(buffer, 0, None);
            }
            {
                let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: labels.then_some(PASS),
                    timestamp_writes: ctx.compute_timestamp_writes(),
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, view, &[0]);
                pass.set_bind_group(2, group, &[]);
                pass.set_bind_group(3, &*constants, &[]);
                pass.dispatch_workgroups(groups.0, groups.1, 1);
            }
            if let Some((buffer, readback)) = counted {
                ctx.encoder.copy_buffer_to_buffer(buffer, 0, &readback.buffer, 0, COUNTER_BYTES);
                readback.state.store(COPIED, Ordering::Release);
            }
        });
    }
}

impl Counts {
    /// Reads every mapped readback, keeping the newest frame's, and on a frame whose pass `runs` takes a free one
    /// for it.
    fn begin(&mut self, runs: bool) {
        for readback in &mut self.readbacks {
            if readback.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            if readback.frame > self.latest.frame {
                // The buffer mapped successfully, so the range is available.
                if let Ok(bytes) = readback.buffer.get_mapped_range(..) {
                    let [marched, hits, fallbacks]: [u32; COUNTERS] =
                        bytemuck::pod_read_unaligned(&bytes[..COUNTER_BYTES as usize]);
                    self.latest = ScreenReflectionCounts { frame: readback.frame, marched, hits, fallbacks };
                }
            }
            readback.buffer.unmap();
            readback.state.store(FREE, Ordering::Release);
        }
        self.frames += 1;
        self.current = runs
            .then(|| {
                self.readbacks.iter().position(|readback| readback.state.load(Ordering::Acquire) == FREE)
            })
            .flatten();
        if let Some(index) = self.current {
            self.readbacks[index].frame = self.frames;
        }
    }
}

/// A frame's uniforms and the buffer the uploads write them to.
#[derive(Debug)]
pub(crate) struct ScreenReflectionUniformsUpload {
    uniforms: ScreenReflectionUniforms,
    buffer: wgpu::Buffer,
}

impl ScreenReflectionUniformsUpload {
    pub(crate) fn bytes(&self) -> &[u8] {
        bytemuck::bytes_of(&self.uniforms)
    }

    pub(crate) fn buffer(&self) -> &wgpu::Buffer {
        &self.buffer
    }
}

/// A transparent 1 × 1 stand-in for the traced reflections, which group 0 binds where nothing traces (a renderer
/// that doesn't, and every inset): its texels are zero, as wgpu clears a texture before its first read.
pub(crate) fn stand_in(device: &wgpu::Device) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("no screen reflections"),
            size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: RESULT_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

/// The march's pipeline for `resolution`'s steps, the counted entry point's if `counted`.
fn build(
    device: &wgpu::Device,
    builds: &PipelineBuilds,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    (resolution, counted): (ScreenReflections, bool),
) -> wgpu::ComputePipeline {
    builds.compute(
        device,
        PipelineFamily::ScreenReflections,
        &wgpu::ComputePipelineDescriptor {
            label: Some(PASS),
            layout: Some(layout),
            module,
            entry_point: Some(if counted {
                "cs_screen_reflections_counted"
            } else {
                "cs_screen_reflections"
            }),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[(override_constant::STEPS, f64::from(resolution.steps()))],
                ..Default::default()
            },
            cache: builds.cache(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trace_is_half_or_a_quarter_of_the_scene_rounded_up() {
        assert_eq!(ScreenReflections::Off.size_for((1920, 1080)), None);
        assert_eq!(ScreenReflections::Half.size_for((1920, 1080)), Some((960, 540)));
        assert_eq!(ScreenReflections::Quarter.size_for((1921, 1083)), Some((481, 271)));
        assert_eq!(ScreenReflections::Quarter.size_for((1, 1)), Some((1, 1)));
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn the_reach_fade_follows_travel_and_both_image_edges() {
        let text = shaders::ShaderFile::ScreenReflections.compiled_in();
        let fade = &text[text.find("fn edge_fade(").unwrap()..text.find("fn step_jitter(").unwrap()];
        let reach = text.lines().find(|line| line.starts_with("const REFLECTION_REACH_FADE:")).unwrap();
        let source = format!("{reach}\n{}", fade.replace("reflections.march.w", &EDGE_FADE.to_string()));
        // The same point nine tenths of the way along a segment, projected
        // from 10 m to an endpoint at 8, 10 or 12 m depth.
        let sample = |end: f32, edge| [0.9 * end / (1.0 + 0.9 * end), 0.1, 1.0 / end, edge];
        let inputs = [
            sample(8.0, 0.5),
            sample(10.0, 0.5),
            sample(12.0, 0.5),
            sample(12.0, EDGE_FADE * 0.5),
            sample(12.0, 0.0),
        ];
        let expression = "vec4f(reflection_confidence(vec2f(0.5), vec2f(input.w), input.x, input.y, input.z),
                                reflection_confidence(vec2f(input.w), vec2f(0.5), input.x, input.y, input.z),
                                0.0, 0.0)";
        let results = shaders::evaluate_on_gpu(&source, None, expression, &inputs);
        for (rgba, expected) in results.iter().zip([0.5, 0.5, 0.5, 0.25, 0.0]) {
            for value in &rgba[..2] {
                assert!((value - expected).abs() < 1e-5, "{rgba:?}, expected {expected}");
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn the_sea_starts_on_the_visible_scene_ray_and_lakes_keep_their_rest_texel() {
        let text = shaders::ShaderFile::ScreenReflections.compiled_in();
        let between = |a: &str, b: &str| &text[text.find(a).unwrap()..text.find(b).unwrap()];
        let start = between("fn water_start(", "fn reflection_start(")
            .replace("textureLoad(reflection_water_depth, id, 0)", "reflections.water.z")
            .replace("rest_normal(vec2<i32>(id), depth)", "up");
        let source = [
            between("struct ScreenReflectionUniforms", "// Group 2,"),
            between("struct ReflectionStart", "fn rest_point("),
            r#"
struct Camera {
    clip_from_world: mat4x4f, world_from_clip: mat4x4f, position: vec3f
}
const x = vec4f(1,0,0,0);
const y = vec4f(0,1,0,0);
const z = vec4f(0,0,1,0);
const w = vec4f(0,0,0,1);
var<private> view: Camera = Camera(mat4x4f(x,y,-w,0.1*z),mat4x4f(x,y,10.*w,-z),vec3f(0));
var<private> reflections: ScreenReflectionUniforms;
const REFLECTION_START_FACING: f32 = 0.95;
fn probe(p: vec4f) -> vec4f {
    reflections.sizes = vec4f(12,12,p.z,p.z);
    reflections.water = vec4f(-p.x,1,p.y,100);
    let scene = vec2f(13.5,17.5) / p.z;
    let at = water_start(vec2u(6,8), scene);
    return vec4f(at.uv, at.depth, max(0.2, at.depth));
}
"#,
            &start,
        ]
        .join("\n");
        let values = shaders::evaluate_on_gpu(
            &source,
            None,
            "probe(input)",
            &[
                [0.02, 0.0, 24.0, 0.0],
                [0.125, 0.0, 24.0, 0.0],
                [0.125, 0.0, 23.0, 0.0],
                [1.0, 0.3, 24.0, 0.0],
            ],
        );
        assert_eq!(values[0][3], 0.2, "the sea before the near plane leaves the scene depth");
        for (sample, side) in values[1..3].iter().zip([24.0, 23.0]) {
            assert!((sample[1] - 17.5 / side).abs() < 1e-5);
            assert!((sample[3] - 0.1 * (35.0 / side - 1.0) / 0.125).abs() < 1e-5);
        }
        assert_eq!(values[3][3], 0.3, "the lake hides the distant sea");
        assert!((values[3][1] - 8.5 / 12.0).abs() < 1e-5);
    }

    #[test]
    fn only_a_temporal_resolve_traces() {
        assert!(traces(ScreenReflections::Half, true));
        assert!(!traces(ScreenReflections::Half, false));
        assert!(!traces(ScreenReflections::Off, true));
        assert_eq!(mask_format(true), wgpu::TextureFormat::Rg8Unorm);
        assert_eq!(mask_format(false), wgpu::TextureFormat::R8Unorm);
    }
}
