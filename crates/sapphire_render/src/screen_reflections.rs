//! Screen-space reflections on the desktops (M6 W10, spec §5.12, "As built (M6 W10)"): what a probe can't show, a
//! character standing in a puddle or a lantern's line across it, traced against the scene prepass's depth into
//! the last resolved frame.
//!
//! # The frame
//!
//! - **The ask.** The plain scene prepass writes, beside the outline mask in its G (the mask's target is
//!   `Rg8Unorm` on a renderer that traces, one byte a pixel more, `R8Unorm` elsewhere), the roughness a
//!   surface may reach where it asks for a traced reflection: on a wet frame a surface facing up asks at a
//!   puddle's or a wet film's roughness (`reflection_ask` in prepass.wgsl, by the `REFLECTION_ASK` constant); on a
//!   dry frame nothing asks. The other prepass pipelines (the characters' section, masked surfaces, outline hulls,
//!   foliage and terrain) write 0. The ask is the frame's weather and the surface's facing alone: the prepass
//!   reads no material, so a dry metal or glossy floor doesn't ask, and a sheltered floor asks and is faded out by
//!   the surface that reads it.
//! - **The march** ([`PASS`], `screen_reflections.wgsl`): one compute pipeline, a pass between the scene prepass
//!   and the main pass, at half the scene's width and height on Desktop-High and a quarter on Desktop-Low
//!   ([`ScreenReflections`]), over the scene pixel at the centre of each of its pixels. A pixel that doesn't ask
//!   writes transparent black and leaves at once, so a tile where none asks costs a read and a write a pixel. A
//!   fixed count of steps along the ray's segment on the screen, each against the prepass's full-resolution depth
//!   with a thickness, then a binary refine (no Hi-Z chain: the kill line wants a cost that doesn't vary with the
//!   picture, and mirror-flat puddles need no cone). A hit reads temporal AA's history where its point was last
//!   frame, by the prepass's velocity there. A frame that isn't wet adds no pass at all.
//! - **The read** (`environment.wgsl`'s `ambient_specular`, `SCREEN_REFLECTIONS`): the environment's wet
//!   pipelines on a renderer that traces sample the result through group 0's binding 25 in the world's
//!   frame group, and mix it over the probe's, the box-corrected probe's or the sky's reflection by its
//!   confidence and their own roughness. A miss, a ray that leaves the screen and a hit whose last place was off
//!   it are 0 and keep that fallback; a hit fades out toward the screen's edges and the reach's end. The insets,
//!   which draw other views through the same pipelines, bind a transparent stand-in.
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
//! Water's and the anime character's reads (the plan's W10 row) aren't built: water keeps its body's probe and
//! the character its reflection add. Nothing is reflected that the frame doesn't see, and the history is a frame
//! old, so a hit on something that moved shows where its pixels were reprojected to.
//!
//! # Counters (R9)
//!
//! [`ScreenReflectionStats`] in `RenderStats::screen_reflections`: whether the pass ran, its pixels (each a
//! pixel that may march) and its size. Hits and fallbacks are the GPU's alone and aren't read back.

use std::num::NonZeroU64;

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
    /// The environment's wet pipelines read the trace (`environment.wgsl`).
    pub const READ: &str = "SCREEN_REFLECTIONS";
    /// The march's steps (`screen_reflections.wgsl`).
    pub const STEPS: &str = "REFLECTION_STEPS";
}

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
    /// The pass ran this frame: a wet frame on a renderer that traces.
    pub ran: bool,
    /// The pixels it ran over, each of which marches where its scene pixel asks: 0 when it didn't run.
    pub pixels: u64,
    /// Its target's size.
    pub size: (u32, u32),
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
}

/// The prepass's targets and temporal AA's history a frame's trace reads, in its graph.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TraceInputs {
    pub depth: TextureId,
    pub normals: TextureId,
    pub mask: TextureId,
    pub velocity: TextureId,
    pub history: TextureId,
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
    /// Group 3: the uniforms and the history's sampler.
    constants: wgpu::BindGroup,
    inputs: CachedBindGroup<6>,
    traced: Option<Traced>,
    uniforms: ScreenReflectionUniforms,
    frames: u32,
    stats: ScreenReflectionStats,
}

/// Group 2's bindings, in [`ScreenReflectionPass::add`]'s order: depth, normals, mask, velocity, history, target.
const INPUT_BINDINGS: [u32; 6] = [3, 4, 5, 6, 7, 9];

impl ScreenReflectionPass {
    /// The pass for `resolution` (not off), its pipeline built from `sources` now: the renderer is made on the
    /// warm-up pool, so it never builds on a frame.
    pub(crate) fn new(
        device: &wgpu::Device,
        layouts: &Layouts,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
        resolution: ScreenReflections,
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
        let constants_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen reflection constants"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: S::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<ScreenReflectionUniforms>() as u64),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: S::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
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
        let constants = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("screen reflection constants"),
            layout: &constants_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&sampler) },
            ],
        });
        let module = shaders::module(device, Program::ScreenReflections, sources);
        let pipeline = build(device, builds, &module, &pipeline_layout, resolution);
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
            uniforms: ScreenReflectionUniforms::default(),
            frames: 0,
            stats: ScreenReflectionStats { enabled: true, ..ScreenReflectionStats::default() },
        }
    }

    /// Its pipeline again from other sources, off the frame thread
    /// ([`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources)).
    pub(crate) fn rebuild(&self) -> Step<wgpu::ComputePipeline> {
        let (device, builds, layout, resolution) =
            (self.device.clone(), self.builds.clone(), self.pipeline_layout.clone(), self.resolution);
        Box::new(move |sources, _| {
            let module = shaders::module(&device, Program::ScreenReflections, sources);
            build(&device, &builds, &module, &layout, resolution)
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

    /// What group 0 binds: the target, once [`Self::fit`] made it.
    pub(crate) fn view(&self) -> Option<&wgpu::TextureView> {
        self.traced.as_ref().map(|traced| &traced.view)
    }

    /// Starts a frame whose scene is `size` pixels: whether it traces (`runs`, a wet frame) and whether the
    /// history is readable (`history`, false on a frame that dropped it), and the uniforms it uploads.
    pub(crate) fn begin(
        &mut self,
        size: (u32, u32),
        runs: bool,
        history: bool,
    ) -> ScreenReflectionUniformsUpload {
        let traced = self.resolution.size_for(size).expect("made only where it traces");
        let divisor = self.resolution.divisor().expect("made only where it traces");
        self.frames = self.frames.wrapping_add(1);
        self.uniforms = ScreenReflectionUniforms {
            sizes: [traced.0 as f32, traced.1 as f32, size.0 as f32, size.1 as f32],
            frame: [divisor as f32, f32::from(u8::from(history)), (self.frames % 64) as f32 / 64.0, 0.0],
            march: [REACH, THICKNESS.0, THICKNESS.1, EDGE_FADE],
        };
        self.stats = ScreenReflectionStats {
            enabled: true,
            ran: runs,
            pixels: if runs { u64::from(traced.0) * u64::from(traced.1) } else { 0 },
            size: traced,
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
        let TraceInputs { depth, normals, mask, velocity, history } = inputs;
        let Self { device, inputs_layout, pipeline, constants, inputs: cache, traced, .. } = self;
        let Some(traced) = traced.as_ref() else { return };
        let groups = (traced.size.0.div_ceil(WORKGROUP), traced.size.1.div_ceil(WORKGROUP));
        graph
            .add_pass(PASS)
            .side_effect()
            .read(depth)
            .read(normals)
            .read(mask)
            .read(velocity)
            .read(history)
            .record(move |ctx| {
                let views = [
                    ctx.view(depth),
                    ctx.view(normals),
                    ctx.view(mask),
                    ctx.view(velocity),
                    ctx.view(history),
                    &traced.view,
                ];
                let group = cache.get_at(
                    device,
                    labels.then_some("screen reflection inputs"),
                    inputs_layout,
                    &views,
                    &INPUT_BINDINGS,
                );
                let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: labels.then_some(PASS),
                    timestamp_writes: ctx.compute_timestamp_writes(),
                });
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, view, &[0]);
                pass.set_bind_group(2, group, &[]);
                pass.set_bind_group(3, &*constants, &[]);
                pass.dispatch_workgroups(groups.0, groups.1, 1);
            });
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

/// The march's pipeline for `resolution`'s steps.
fn build(
    device: &wgpu::Device,
    builds: &PipelineBuilds,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    resolution: ScreenReflections,
) -> wgpu::ComputePipeline {
    builds.compute(
        device,
        PipelineFamily::ScreenReflections,
        &wgpu::ComputePipelineDescriptor {
            label: Some(PASS),
            layout: Some(layout),
            module,
            entry_point: Some("cs_screen_reflections"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[(override_constant::STEPS, f64::from(resolution.steps()))],
                ..Default::default()
            },
            cache: None,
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
    fn only_a_temporal_resolve_traces() {
        assert!(traces(ScreenReflections::Half, true));
        assert!(!traces(ScreenReflections::Half, false));
        assert!(!traces(ScreenReflections::Off, true));
        assert_eq!(mask_format(true), wgpu::TextureFormat::Rg8Unorm);
        assert_eq!(mask_format(false), wgpu::TextureFormat::R8Unorm);
    }
}
