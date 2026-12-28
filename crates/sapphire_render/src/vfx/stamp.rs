//! Footprints' stamps (M6 V7): [`FramePacket::stamps`](crate::FramePacket), each a quad lying on the ground where
//! a foot landed, its shape a layer of the generated stamp atlas (`sapphire_look::vfx::stamp`: R the depth, G the
//! rim's lift), drawn by one pipeline of the decals' family ([`PipelineFamily::Decals`]) through
//! `shaders/vfx_decal.wgsl`'s `fs_vfx_stamp`. **Nothing of it exists until a frame has a stamp,** or a load declares
//! them ([`PipelineInventory::footprints`](crate::PipelineInventory)): then the pipeline, the atlas (8 layers of
//! 512² R8G8 with their levels, 5.6 MB) and a buffer, all at once.
//!
//! - **What the atlas costs to make:** it's generated, not read: [`stamp_atlas`] evaluates a shape's
//!   signed distances at every full-size texel (8 × 512², about 2.1 M samples) and box-halves the levels, on the
//!   CPU. One immutable copy remains in memory after first use, shared across renderers. Each renderer
//!   uploads its own GPU copy. Declared, that is the warm-up's work, off
//!   the frame's thread; an undeclared first stamp makes it on the frame's thread, a hitch the warm-up exists to
//!   avoid. Its 5,592,400 bytes count in `VfxRenderStats::stamp_atlas_bytes` while it's held.
//! - **Where they draw:** in the main pass with the decals, on every tier, first of them: after the opaque and
//!   alpha-tested surfaces, so a character's feet cover them by depth, and before a scorch or a telegraph, which
//!   lie over them. Depth-tested and pulled toward the eye as a decal is ([`super::decal::PULL`],
//!   [`super::decal::SLOPE_BIAS`]), writing none.
//! - **What they do:** multiply what the main pass drew there (blend zero, source), never add: the ground toward the
//!   print's shade by its depth, and where weather's cover lies there (`cover.wgsl`'s patches, facing and shelter, as
//!   the terrain or the mesh reads them), toward the cover's own cool shade, so a print in snow reads as a
//!   shadowed hollow, never a stain; the whole pixel scaled by the key light's bend over the depth's slope (ambient
//!   too), the wall facing the light lit and the far one shaded; the rim a little lifted. The fog in front scales the
//!   whole fogged pixel, as a darkening decal's. Scene color's alpha is never written. In a trench pressed into the
//!   snow (M6 V8b, [`trenches`](crate::trenches)) a print takes the darker of its shade and the trench's floor's.
//! - **Where they lie:** 2 cm over the ground along its normal (the shader's `STAMP_LIFT`), so a quad laid flat on
//!   a terrain's triangles, which a coarser level may draw a centimetre higher, still passes the depth test.
//! - **What they can't do:** a stamp is flat, not projected, so it doesn't wrap over a step's edge; its bend
//!   can't see a cast shadow, so a print in a shadow bends the key light it doesn't get, by at most
//!   [`STAMP_BEND`](self) of it; and it changes no normal a later pass reads.
//! - **Not in debug views,** which replay the main pass's meshes, as the decals aren't.

use std::sync::LazyLock;

use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use sapphire_look::{
    STAMP_LEVELS, STAMP_SHAPES, STAMP_SIDE, STAMP_TEXEL_BYTES, StampShape, VfxStamp, stamp_atlas,
};
use sapphire_rhi::wgpu;

use super::decal::{PULL, SLOPE_BIAS};
use super::{VfxMaker, sane};
use crate::buffer::{self, GrowableBuffer};
use crate::counts::PassCounts;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};

/// The atlas's bytes on the GPU: every shape's 512² layer and its levels, 2 bytes a texel (5,592,400, on every
/// tier), counted while it's made ([`VfxStamps::atlas_bytes`]).
pub(crate) const ATLAS_BYTES: u64 = {
    let (mut level, mut texels) = (0, 0u64);
    while level < STAMP_LEVELS {
        let side = (STAMP_SIDE >> level) as u64;
        texels += side * side;
        level += 1;
    }
    texels * STAMP_SHAPES as u64 * STAMP_TEXEL_BYTES as u64
};

/// The name of the shader's constant [`PULL`] arrives by, as the decals'.
const PULL_CONSTANT: &str = "VFX_DECAL_PULL";

/// Stamps the buffer holds when first made: the largest tier's pool, so it never grows in a walk.
const INITIAL_STAMPS: u64 = 64;

/// The largest a stamp may be across or along, metres: a slide's skid is under one.
const MAX_STAMP_SIZE: f32 = 4.0;

/// A stamp (`VfxStamp` in `vfx_decal.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuVfxStamp {
    world_from_local: [[f32; 4]; 4],
    /// Across, along, the atlas layer, how deep it still reads.
    size: [f32; 4],
    /// Its shade and the cover to sample (0 off, 1 mesh, 2 terrain).
    shade: [f32; 4],
}

impl GpuVfxStamp {
    /// `stamp`, unless where it lies, how it's turned or its size isn't sound, or it reads no depth: its shade and
    /// depth are made safe, its shape held to the atlas. `cover`: whether the renderer draws the weather's cover
    /// (`CoverSurfaceSettings::cover`), so the print takes the cover's shade where it lies.
    pub(crate) fn new(stamp: &VfxStamp, cover: bool) -> Option<Self> {
        if !(stamp.position.is_finite() && stamp.rotation.is_finite()) {
            return None;
        }
        let rotation = stamp.rotation.normalize();
        let sized = |value: f32| value.is_finite() && value > 0.0 && value <= MAX_STAMP_SIZE;
        if !(rotation.is_finite() && sized(stamp.size.x) && sized(stamp.size.y)) {
            return None;
        }
        let depth = sane(stamp.depth, 1.0);
        if depth <= 0.0 {
            return None;
        }
        let shade = stamp.shade.to_array().map(|channel| sane(channel, 1.0));
        // Past the last shape, the look's own fallback, a boot, as the stage sized it (`StampShape::of`).
        let layer = StampShape::of(stamp.shape).layer();
        let mode = if !cover {
            0.0
        } else if stamp.terrain {
            2.0
        } else {
            1.0
        };
        Some(Self {
            world_from_local: Mat4::from_rotation_translation(rotation, stamp.position).to_cols_array_2d(),
            size: [stamp.size.x, stamp.size.y, f32::from(layer), depth],
            shade: [shade[0], shade[1], shade[2], mode],
        })
    }
}

/// What the stamps' pipeline is built with: fixed for a renderer's life.
#[derive(Clone, Debug)]
pub(super) struct StampBuilder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    samples: u32,
    depth_format: wgpu::TextureFormat,
    /// The trenches' constant (M6 V8b, `SnowPressSettings::trench_constant`).
    trenches: Option<(&'static str, f64)>,
    builds: PipelineBuilds,
}

/// What's there multiplied by the output.
const MULTIPLY_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::Src,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};

impl StampBuilder {
    /// The stamps' pipeline of the main pass, as a decal's: its samples and depth, testing and never writing it,
    /// pulled toward the eye; a strip of four corners per instance; the color alone written, multiplied.
    fn pipeline(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let mut constants = vec![(PULL_CONSTANT, f64::from(PULL))];
        constants.extend(self.trenches);
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        self.builds.render(
            &self.device,
            PipelineFamily::Decals,
            &wgpu::RenderPipelineDescriptor {
                label: Some("vfx stamp"),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_vfx_stamp"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: self.depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: wgpu::DepthBiasState { constant: 0, slope_scale: SLOPE_BIAS, clamp: 0.0 },
                }),
                multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_vfx_stamp"),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_COLOR_FORMAT,
                        blend: Some(MULTIPLY_BLEND),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

/// The stamps' pipeline.
#[derive(Clone, Debug)]
pub(crate) struct StampPipeline {
    pub(super) stamp: wgpu::RenderPipeline,
}

impl StampPipeline {
    pub(super) const COUNT: u32 = 1;

    fn build(builder: &StampBuilder, sources: &ShaderSources, on: BuildOn) -> Self {
        let module = shaders::module(&builder.device, Program::VfxDecal, sources);
        let module = &module;
        let mut built = on.run(vec![move || builder.pipeline(module)]);
        Self { stamp: built.pop().expect("one built") }
    }
}

fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    use wgpu::ShaderStages as S;
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx stamp buffers"),
        entries: &[
            // After the decals' own two: the program declares both sets. The fragment stage's storage buffers are
            // all taken (`frame.wgsl`).
            entry(
                2,
                S::VERTEX,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<GpuVfxStamp>() as u64),
                },
            ),
            entry(
                3,
                S::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
            ),
            entry(4, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
        ],
    })
}

fn builder(maker: &VfxMaker) -> (StampBuilder, wgpu::BindGroupLayout) {
    let buffers = layout(&maker.device);
    let layout = maker.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vfx stamp"),
        bind_group_layouts: &[Some(&maker.frame_layout), Some(&maker.view_layout), Some(&buffers)],
        immediate_size: 0,
    });
    let builder = StampBuilder {
        device: maker.device.clone(),
        layout,
        samples: maker.samples,
        depth_format: maker.depth_format,
        trenches: maker.trenches,
        builds: maker.builds.clone(),
    };
    (builder, buffers)
}

/// One set of texels for every device and quality tier in this process.
fn atlas_levels() -> &'static [Vec<Vec<u8>>] {
    static LEVELS: LazyLock<Vec<Vec<Vec<u8>>>> = LazyLock::new(stamp_atlas);
    &LEVELS
}

/// The atlas on the GPU, every shape's levels uploaded.
fn upload_atlas(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let atlas = atlas_levels();
    let mip_level_count = atlas[0].len() as u32;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vfx stamp atlas"),
        size: wgpu::Extent3d {
            width: STAMP_SIDE,
            height: STAMP_SIDE,
            depth_or_array_layers: STAMP_SHAPES as u32,
        },
        mip_level_count,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rg8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, levels) in atlas.iter().enumerate() {
        for (level, texels) in levels.iter().enumerate() {
            let side = (STAMP_SIDE >> level).max(1);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d { x: 0, y: 0, z: layer as u32 },
                    aspect: wgpu::TextureAspect::All,
                },
                texels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(side * STAMP_TEXEL_BYTES as u32),
                    rows_per_image: Some(side),
                },
                wgpu::Extent3d { width: side, height: side, depth_or_array_layers: 1 },
            );
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// Everything the stamps make when the first is drawn.
#[derive(Debug)]
pub(crate) struct StampGpu {
    builder: StampBuilder,
    pipeline: StampPipeline,
    stamps: GrowableBuffer,
    atlas: wgpu::TextureView,
    sampler: wgpu::Sampler,
    layout: wgpu::BindGroupLayout,
    group: wgpu::BindGroup,
}

fn group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    stamps: &wgpu::Buffer,
    atlas: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vfx stamp buffers"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 2, resource: stamps.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(atlas) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

impl StampGpu {
    fn make(maker: &VfxMaker, queue: &wgpu::Queue, sources: &ShaderSources, on: BuildOn) -> Self {
        let (builder, layout) = builder(maker);
        let pipeline = StampPipeline::build(&builder, sources, on);
        let device = &builder.device;
        let limit = device.limits().max_storage_buffer_binding_size;
        let capacity = INITIAL_STAMPS * size_of::<GpuVfxStamp>() as u64;
        let stamps = GrowableBuffer::new(device, "vfx stamps", wgpu::BufferUsages::STORAGE, capacity, limit);
        let atlas = upload_atlas(device, queue);
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx stamp atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let group = group(device, &layout, stamps.buffer(), &atlas, &sampler);
        Self { builder, pipeline, stamps, atlas, sampler, layout, group }
    }
}

/// The frame's stamps' share of the effects ([`super::Vfx`] holds it).
#[derive(Debug, Default)]
pub(crate) struct VfxStamps {
    gpu: Option<Box<StampGpu>>,
    /// This frame's stamps.
    packed: Vec<GpuVfxStamp>,
    /// Stamps left out because they weren't sound or didn't fit the buffer's limit.
    pub(super) rejected: u32,
}

impl VfxStamps {
    /// Makes what the first stamp needs, the atlas among it, and builds the pipeline, unless they're made.
    pub(super) fn build(
        &mut self,
        maker: &VfxMaker,
        queue: &wgpu::Queue,
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        if self.gpu.is_none() {
            self.gpu = Some(Box::new(StampGpu::make(maker, queue, sources, on)));
        }
    }

    /// Whether they're built.
    pub(super) fn held(&self) -> bool {
        self.gpu.is_some()
    }

    /// The atlas's bytes on the GPU: [`ATLAS_BYTES`] once it's made, by a warm-up or the first stamp, else 0.
    pub(super) fn atlas_bytes(&self) -> u64 {
        if self.held() { ATLAS_BYTES } else { 0 }
    }

    /// A warm-up's step: what [`Self::build`] would make, off the frame. `None` when it's made.
    pub(super) fn warm(
        &self,
        maker: VfxMaker,
        queue: &wgpu::Queue,
        on: BuildOn,
    ) -> Option<Step<Box<StampGpu>>> {
        if self.gpu.is_some() {
            return None;
        }
        let queue = queue.clone();
        Some(Box::new(move |sources, _| Box::new(StampGpu::make(&maker, &queue, sources, on))))
    }

    /// Takes what a warm-up made, unless the first stamp made its own meanwhile.
    pub(super) fn adopt(&mut self, made: Box<StampGpu>) {
        if self.gpu.is_none() {
            self.gpu = Some(made);
        }
    }

    pub(super) fn pipelines(&self) -> u32 {
        if self.gpu.is_some() { StampPipeline::COUNT } else { 0 }
    }

    /// The pipeline anew from new sources, if it's built.
    pub(super) fn rebuild(&self) -> Option<Step<StampPipeline>> {
        let builder = self.gpu.as_ref()?.builder.clone();
        Some(Box::new(move |sources, _cancel| StampPipeline::build(&builder, sources, BuildOn::ThisThread)))
    }

    pub(super) fn set_pipelines(&mut self, pipeline: StampPipeline) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.pipeline = pipeline;
        }
    }

    /// Clears the last frame's stamps.
    pub(super) fn clear(&mut self) {
        self.packed.clear();
        self.rejected = 0;
    }

    /// Packs `stamps`, taking the cover's shade where `cover` (the renderer draws the weather's cover), and sizes
    /// their buffer. [`Self::build`] first.
    pub(super) fn prepare(
        &mut self,
        (stamps, cover): (&[VfxStamp], bool),
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) {
        self.clear();
        let Some(gpu) = self.gpu.as_mut() else { return };
        let size = size_of::<GpuVfxStamp>() as u64;
        let fits = &stamps[..stamps.len().min(gpu.stamps.max_items(size) as usize)];
        self.packed.extend(fits.iter().filter_map(|stamp| GpuVfxStamp::new(stamp, cover)));
        self.rejected = (stamps.len() - self.packed.len()) as u32;
        if gpu.stamps.reserve(device, queue, self.packed.len() as u64 * size, 0) {
            gpu.group = group(device, &gpu.layout, gpu.stamps.buffer(), &gpu.atlas, &gpu.sampler);
        }
    }

    pub(super) fn count(&self) -> u32 {
        self.packed.len() as u32
    }

    pub(super) fn bytes(&self) -> u64 {
        (self.packed.len() * size_of::<GpuVfxStamp>()) as u64
    }

    /// This frame's upload and draw, `None` with no stamps.
    pub(super) fn split_for_record(&self) -> Option<(StampUpload<'_>, StampDraw<'_>)> {
        if self.packed.is_empty() {
            return None;
        }
        let gpu = self.gpu.as_ref()?;
        let upload = StampUpload { stamps: &self.packed, buffer: gpu.stamps.buffer() };
        let draw =
            StampDraw { pipeline: &gpu.pipeline.stamp, group: &gpu.group, count: self.packed.len() as u32 };
        Some((upload, draw))
    }
}

/// The stamps' upload.
#[derive(Debug)]
pub(crate) struct StampUpload<'a> {
    stamps: &'a [GpuVfxStamp],
    buffer: &'a wgpu::Buffer,
}

impl StampUpload<'_> {
    pub(super) fn write(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        buffer::stage(belt, encoder, self.buffer, 0, bytemuck::cast_slice(self.stamps));
    }
}

/// The stamps' draw in the main pass, before the decals (see the module docs).
#[derive(Clone, Copy, Debug)]
pub(crate) struct StampDraw<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    group: &'a wgpu::BindGroup,
    count: u32,
}

impl StampDraw<'_> {
    /// Binds `frame`, the world's frame group, as group 0, and its own group 2; group 1 stays as the main pass
    /// bound it. What it drew: one call, a quad of two triangles a stamp.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) -> PassCounts {
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(2, self.group, &[]);
        pass.set_pipeline(self.pipeline);
        pass.draw(0..4, 0..self.count);
        PassCounts::call(self.count, 2)
    }
}

#[cfg(test)]
mod tests {
    use glam::{Quat, Vec2, Vec3};

    use super::*;

    fn stamp() -> VfxStamp {
        VfxStamp {
            terrain: false,
            position: Vec3::new(1.0, 0.0, 2.0),
            rotation: Quat::IDENTITY,
            size: Vec2::new(0.14, 0.32),
            shape: 3,
            shade: Vec3::new(0.6, 0.55, 0.5),
            depth: 0.75,
        }
    }

    /// A stamp packs where it lies, its size, layer and depth; what isn't sound is made safe or left out.
    #[test]
    fn a_stamp_packs_and_bad_values_are_made_safe_or_left_out() {
        let packed = GpuVfxStamp::new(&stamp(), true).expect("packed");
        assert_eq!(packed.world_from_local[3], [1.0, 0.0, 2.0, 1.0]);
        assert_eq!(packed.size, [0.14, 0.32, 3.0, 0.75]);
        assert_eq!(packed.shade, [0.6, 0.55, 0.5, 1.0], "the cover's shade where it lies");
        let terrain = VfxStamp { terrain: true, ..stamp() };
        assert_eq!(GpuVfxStamp::new(&terrain, true).unwrap().shade[3], 2.0);
        assert_eq!(GpuVfxStamp::new(&terrain, false).unwrap().shade[3], 0.0);
        let bare = GpuVfxStamp::new(&stamp(), false).expect("packed");
        assert_eq!(bare.shade, [0.6, 0.55, 0.5, 0.0], "with the cover off, its own shade under any snow");
        let wild = VfxStamp { shape: 200, shade: Vec3::new(f32::NAN, 7.0, -1.0), ..stamp() };
        let safe = GpuVfxStamp::new(&wild, true).expect("packed");
        assert_eq!(safe.size[2], 0.0, "past the last shape a boot, as the look maps it");
        assert!(safe.shade.iter().all(|channel| (0.0..=1.0).contains(channel)), "{:?}", safe.shade);
        assert!(GpuVfxStamp::new(&VfxStamp { depth: 0.0, ..stamp() }, true).is_none(), "reads nothing");
        assert!(GpuVfxStamp::new(&VfxStamp { size: Vec2::new(0.0, 0.3), ..stamp() }, true).is_none());
        assert!(GpuVfxStamp::new(&VfxStamp { position: Vec3::NAN, ..stamp() }, true).is_none());
    }

    /// The atlas's bytes are its levels' texels, as `upload_atlas` writes them.
    #[test]
    fn the_atlas_counts_every_level_it_uploads() {
        let atlas = atlas_levels();
        assert!(std::ptr::eq(atlas, atlas_levels()));
        assert_eq!(atlas, stamp_atlas().as_slice());
        let texels: usize = atlas.iter().flatten().map(Vec::len).sum();
        assert_eq!(ATLAS_BYTES, texels as u64);
        assert_eq!(ATLAS_BYTES, 5_592_400);
    }

    #[test]
    fn the_gpu_stamp_is_laid_out_as_the_shader_reads_it() {
        assert_eq!(size_of::<GpuVfxStamp>(), 96);
        assert_eq!(size_of::<GpuVfxStamp>() % 16, 0);
    }
}
