//! The frame's effect meshes (M5 L5): [`VfxFrame::meshes`](sapphire_look::VfxFrame), generated shapes
//! `sapphire_vfx` places and colors, drawn one indexed instance each through `shaders/vfx_mesh.wgsl`. A family of
//! their own ([`PipelineFamily::EffectMeshes`]), apart from the sprites': its own pipelines, uniforms, buffers and
//! pattern array, and the world's frame group ([`FrameGroup::World`](crate::pipelines::FrameGroup)). **Nothing of
//! it exists until a frame has a mesh**, or a load declares them
//! ([`PipelineInventory::effect_meshes`](crate::PipelineInventory)): a frame of sprites alone builds none of it.
//!
//! - **Where they draw:** where sprites draw, by the same rules (the parent module's docs): after the resolve
//!   under temporal AA, testing depth by hand and fading into what's behind; at the end of the main pass
//!   without, against its depth, with no soft fade. They take the sprites' blends: premultiplied, `additive`
//!   between light and a surface that covers. They write no depth, and draw both faces.
//! - **Their order** is the sprites': back to front by their middles' view depth, each mesh just before the
//!   first sprite nearer than its middle, so a mesh and the sprites of its own effect sort together. Ribbons
//!   keep their places among the sprites; a mesh nearer than every sprite draws after them all.
//! - **Unlit:** a mesh's colors are relative to the display, as an emissive sprite's: × 1/exposure.
//! - **Patterns** are `VfxPattern`'s, rasterized here into an array at first use, a mip chain each, sampled
//!   repeating so a scroll never shows a seam. A flipbook reads one cell of its sheet, and the next to blend.
//! - **Distortion (M5 L6)** is the `distortion` module's: a layer that bends draws into a buffer of offsets
//!   smaller than the frame, so it has pipelines of its own, and shares only this module's packing, shapes and
//!   patterns. A layer that only bends is never one of these meshes.
//! - **Ground decals (M5 L7)** can reuse the rest: a `Card` laid flat is a ground-facing quad, the shape list
//!   ([`VfxMeshShape`]) is where an SDF shape's quad joins, and the document's layer, the order and the draw
//!   point are the same.
//! - **Mesh particles (M6 N7)** are [`VfxFrame::mesh_particles`](sapphire_look::VfxFrame): particles each drawn as
//!   a shape, packed as meshes of a solid pattern into the same buffer and sorted with the layers, each by its own
//!   middle. Next to each other in that order, particles of one shape and one light draw as one instanced call, a
//!   run; a layer is never in one, so a frame of layers draws its calls as it always has. An unlit particle draws
//!   through the layers' pipelines; a [banded](sapphire_look::VfxMeshParticle::banded) one through the **banded
//!   variant** (`vs_vfx_mesh_banded` and `fs_vfx_mesh_banded`, a family of its own,
//!   [`PipelineInventory::effect_mesh_bands`](crate::PipelineInventory)), which takes N5's banded light by each
//!   face's own normal and hides a closed solid's far faces. Its mask is the layers' mask: banded light changes no
//!   coverage.

use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use sapphire_look::vfx::mesh::PATTERN_SIZE;
use sapphire_look::{VfxMesh, VfxMeshParticle, VfxMeshShape, VfxMeshVertex, VfxPattern};
use sapphire_rhi::wgpu;

use super::{COLOR_BLEND, COLOR_MAX, FogConstants, MASK_BLEND, VfxMaker, fog_of, sane, sane_color};
use crate::CameraData;
use crate::bind_cache::CachedBindGroup;
use crate::buffer::{self, GrowableBuffer};
use crate::counts::PassCounts;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{DEPTH_FORMAT, SCENE_COLOR_FORMAT};
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};

/// The name of the shader's constant: the pipeline draws over the resolved frame.
const AFTER_RESOLVE_CONSTANT: &str = "VFX_MESH_AFTER_RESOLVE";

/// `GpuVfxMesh::flags`: the erosion is on, and the pattern is read as a flipbook.
pub(super) const ERODES: u32 = 1;
pub(super) const FLIPBOOK: u32 = 2;
/// `GpuVfxMesh::flags` of a mesh particle (M6 N7): it takes banded light, and it's a closed solid that covers once,
/// the layers' colour pipeline drawing its front faces alone and the banded variant hiding its far faces. A layer
/// sets neither. Bit 2 is kept for `DISTORTS` (`vfx_mesh.wgsl`).
pub(super) const BANDED: u32 = 8;
pub(super) const SOLID: u32 = 16;
/// A mesh particle (M6 N16): drawn at least `VFX_MESH_PARTICLE_MIN_PIXELS` (3) of the target's pixels long however
/// far, grown about its middle, so a far leaf on a phone is a fleck rather than nothing (`vfx_mesh.wgsl`). A mesh
/// layer never is, so a ring growing from nothing isn't a dot at its birth.
pub(super) const PARTICLE: u32 = 32;

/// Meshes the buffer holds when first made, so it never grows in a fight on any tier: the most a frame draws on the
/// top one, two worlds' each (the fight's and the world's, M6 N9), each Desktop-High's 32 layers (`VfxBudget`'s
/// `max_meshes`) and 256 mesh particles (`max_mesh_particles`, M6 N7): 576 of 176 bytes, about 99 KB, made only
/// once a library has meshes. The renderer doesn't see the tier's budget, so a phone's is as big.
const INITIAL_MESHES: u64 = 2 * (32 + 256);

/// A mesh (`VfxMesh` in `vfx_mesh.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GpuVfxMesh {
    pub(super) world_from_local: [[f32; 4]; 4],
    color: [f32; 3],
    pub(super) alpha: f32,
    edge_color: [f32; 3],
    pub(super) edge: f32,
    pub(super) scroll: [f32; 2],
    pub(super) tiling: [f32; 2],
    pub(super) mask_tiling: [f32; 2],
    pub(super) threshold: f32,
    additive: f32,
    pub(super) cells: [f32; 4],
    pub(super) cell_size: [f32; 2],
    pub(super) blend: f32,
    pub(super) soft: f32,
    pub(super) pattern: u32,
    pub(super) mask: u32,
    pub(super) flags: u32,
    /// How much of the frame's fog lies over it, 0 to 1 (M6 W8b).
    pub(super) fog: f32,
}

/// `VfxMeshUniforms` in `vfx_mesh.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub(crate) struct GpuVfxMeshUniforms {
    target_size: [f32; 4],
    emissive: f32,
    padding: [f32; 3],
}

/// A tiling's repeats: finite and above 0, at most this many.
const MAX_TILING: f32 = 64.0;

fn tiling(value: glam::Vec2) -> [f32; 2] {
    value.to_array().map(|c| if c.is_finite() && c > 0.0 { c.min(MAX_TILING) } else { 1.0 })
}

impl GpuVfxMesh {
    /// `mesh`, unless where it stands or how it's turned isn't finite: its colors and shares are made safe.
    pub(super) fn new(mesh: &VfxMesh) -> Option<Self> {
        let scale = mesh.scale.max(Vec3::ZERO).min(Vec3::splat(1e4));
        if !(mesh.position.is_finite() && mesh.rotation.is_finite() && scale.is_finite()) {
            return None;
        }
        let rotation = mesh.rotation.normalize();
        if !rotation.is_finite() {
            return None;
        }
        let world_from_local = Mat4::from_scale_rotation_translation(scale, rotation, mesh.position);
        let mut flags = 0;
        let (mut edge_color, mut edge, mut threshold, mut mask, mut mask_tiling) =
            ([0.0; 3], 0.0, 0.0, VfxPattern::Solid.layer(), [1.0; 2]);
        if let Some(erosion) = mesh.erosion {
            flags |= ERODES;
            edge_color = sane_color(erosion.edge_color);
            edge = sane(erosion.edge, 1.0);
            threshold = sane(erosion.threshold, 1.0);
            mask = erosion.mask.layer();
            mask_tiling = tiling(erosion.tiling);
        }
        let (mut cells, mut cell_size, mut blend) = ([0.0; 4], [1.0; 2], 0.0);
        if let Some(book) = mesh.flipbook.filter(|book| book.columns > 0 && book.rows > 0) {
            flags |= FLIPBOOK;
            let (columns, rows) = (book.columns as f32, book.rows as f32);
            let corner = |frame: u32| {
                let last = u64::from(book.columns) * u64::from(book.rows) - 1;
                let frame = u64::from(frame).min(last) as u32;
                [(frame % book.columns) as f32 / columns, (frame / book.columns) as f32 / rows]
            };
            let (now, next) = (corner(book.frame), corner(book.next));
            cells = [now[0], now[1], next[0], next[1]];
            cell_size = [1.0 / columns, 1.0 / rows];
            blend = sane(book.blend, 1.0);
        }
        let scroll = mesh.scroll.to_array().map(|c| if c.is_finite() { c.rem_euclid(1.0) } else { 0.0 });
        Some(Self {
            world_from_local: world_from_local.to_cols_array_2d(),
            color: sane_color(mesh.color),
            alpha: sane(mesh.alpha, 1.0),
            edge_color,
            edge,
            scroll,
            tiling: tiling(mesh.tiling),
            mask_tiling,
            threshold,
            additive: sane(mesh.additive, 1.0),
            cells,
            cell_size,
            blend,
            soft: if mesh.soft.is_finite() && mesh.soft > 0.0 { mesh.soft.min(COLOR_MAX) } else { 1e-3 },
            pattern: mesh.pattern.layer(),
            mask,
            flags,
            fog: sane(mesh.fog, 1.0),
        })
    }

    /// A mesh particle (M6 N7) as a mesh: its shape at its scale on every axis, its color and opacity over a solid
    /// pattern, under the world's fog, marked banded and solid as it is. `None` as [`Self::new`].
    pub(super) fn particle(particle: &VfxMeshParticle) -> Option<Self> {
        let mut packed = Self::new(&VfxMesh {
            shape: particle.shape,
            position: particle.position,
            rotation: particle.rotation,
            scale: Vec3::splat(particle.scale),
            color: particle.color,
            alpha: particle.alpha,
            additive: particle.additive,
            soft: particle.soft,
            fog: 1.0,
            pattern: VfxPattern::Solid,
            tiling: glam::Vec2::ONE,
            scroll: glam::Vec2::ZERO,
            erosion: None,
            flipbook: None,
        })?;
        packed.flags |= PARTICLE
            | if particle.banded { BANDED } else { 0 }
            | if particle.shape.is_solid() { SOLID } else { 0 };
        Some(packed)
    }
}

/// The patterns at each level of a square of `size`: `VfxPattern::ALL`'s layers, each level a mean of the one
/// above, down to one texel. Generated in code, so no art is involved.
fn generate_patterns(size: u32) -> Vec<Vec<Vec<u8>>> {
    let levels = u32::BITS - size.leading_zeros();
    VfxPattern::ALL
        .map(|pattern| {
            let at = |index: u32| (index as f32 + 0.5) / size as f32;
            let mut mips: Vec<Vec<f32>> = Vec::with_capacity(levels as usize);
            mips.push(
                (0..size)
                    .flat_map(|y| (0..size).map(move |x| (x, y)))
                    .map(|(x, y)| pattern.coverage(at(x), at(y)))
                    .collect(),
            );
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
            mips.into_iter()
                .map(|mip| mip.into_iter().map(|value| (value * 255.0).round() as u8).collect())
                .collect()
        })
        .to_vec()
}

/// The patterns on the GPU, every level uploaded.
pub(super) fn upload_patterns(device: &wgpu::Device, queue: &wgpu::Queue) -> wgpu::TextureView {
    let levels = generate_patterns(PATTERN_SIZE);
    let array = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("vfx mesh patterns"),
        size: wgpu::Extent3d {
            width: PATTERN_SIZE,
            height: PATTERN_SIZE,
            depth_or_array_layers: VfxPattern::ALL.len() as u32,
        },
        mip_level_count: levels[0].len() as u32,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, mips) in levels.iter().enumerate() {
        for (level, texels) in mips.iter().enumerate() {
            let side = (PATTERN_SIZE >> level).max(1);
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &array,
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
    array.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// Where a shape's triangles are in the shared buffers.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ShapeRange {
    pub(super) indices: (u32, u32),
    pub(super) base_vertex: i32,
}

/// Every shape's triangles in one vertex buffer and one index buffer.
#[derive(Clone, Debug)]
pub(super) struct Shapes {
    pub(super) vertices: wgpu::Buffer,
    pub(super) indices: wgpu::Buffer,
    pub(super) ranges: [ShapeRange; VfxMeshShape::ALL.len()],
}

impl Shapes {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let (mut vertices, mut indices) = (Vec::<VfxMeshVertex>::new(), Vec::<u16>::new());
        let mut ranges = [ShapeRange::default(); VfxMeshShape::ALL.len()];
        for shape in VfxMeshShape::ALL {
            let geometry = shape.geometry();
            let first = indices.len() as u32;
            ranges[shape.index()] = ShapeRange {
                indices: (first, first + geometry.indices.len() as u32),
                base_vertex: vertices.len() as i32,
            };
            vertices.extend_from_slice(&geometry.vertices);
            indices.extend_from_slice(&geometry.indices);
        }
        // Whole words: a buffer's size is a multiple of four.
        if indices.len() % 2 == 1 {
            indices.push(0);
        }
        // Made on a warm-up job, where a device may be lost: no API that panics on one.
        let buffer = |label, contents: &[u8], usage| buffer::filled(device, Some(label), contents, usage);
        Self {
            vertices: buffer("vfx mesh shapes", bytemuck::cast_slice(&vertices), wgpu::BufferUsages::VERTEX),
            indices: buffer(
                "vfx mesh shape indices",
                bytemuck::cast_slice(&indices),
                wgpu::BufferUsages::INDEX,
            ),
            ranges,
        }
    }
}

/// What the meshes' pipelines are built with: fixed for a renderer's life.
#[derive(Clone, Debug)]
pub(super) struct MeshBuilder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    samples: u32,
    depth_format: wgpu::TextureFormat,
    after_resolve: bool,
    /// The fog's constants its colour pipelines take (M6 V17), as the sprites'.
    fog: FogConstants,
    builds: PipelineBuilds,
}

pub(super) const VERTEX_ATTRIBUTES: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2, 2 => Float32];

impl MeshBuilder {
    /// As the sprites' `Builder::pipeline`, of triangle lists from the shapes' buffer, both faces: `entries` the
    /// vertex and fragment stages', in `family`.
    fn pipeline(
        &self,
        module: &wgpu::ShaderModule,
        (label, family): (&'static str, PipelineFamily),
        (vertex, fragment): (&'static str, &'static str),
        blend: wgpu::BlendState,
        write_mask: wgpu::ColorWrites,
        after_resolve: bool,
    ) -> wgpu::RenderPipeline {
        let resolve = (AFTER_RESOLVE_CONSTANT, if after_resolve { 1.0 } else { 0.0 });
        let constants: Vec<(&str, f64)> =
            std::iter::once(resolve).chain(fog_of(&self.fog, write_mask)).collect();
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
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
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vertex),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: size_of::<VfxMeshVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &VERTEX_ATTRIBUTES,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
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
        let (after_resolve, family) = (self.after_resolve, PipelineFamily::EffectMeshes);
        let entries = ("vs_vfx_mesh", "fs_vfx_mesh");
        self.pipeline(
            module,
            ("vfx mesh", family),
            entries,
            COLOR_BLEND,
            wgpu::ColorWrites::COLOR,
            after_resolve,
        )
    }

    fn mask(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        self.pipeline(
            module,
            ("vfx mesh mask", PipelineFamily::EffectMeshes),
            ("vs_vfx_mesh", "fs_vfx_mesh_mask"),
            MASK_BLEND,
            wgpu::ColorWrites::ALPHA,
            false,
        )
    }

    /// The banded variant (M6 N7): banded mesh particles' colour, by entry points of its own.
    fn banded(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let (after_resolve, family) = (self.after_resolve, PipelineFamily::EffectMeshBands);
        let entries = ("vs_vfx_mesh_banded", "fs_vfx_mesh_banded");
        let label = ("vfx mesh banded", family);
        self.pipeline(module, label, entries, COLOR_BLEND, wgpu::ColorWrites::COLOR, after_resolve)
    }
}

/// Which of the meshes' pipelines a build is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Color,
    Mask,
    Banded,
}

/// The meshes' pipelines built so far, and the module later ones come from.
#[derive(Clone, Debug)]
pub(crate) struct MeshPipelines {
    module: wgpu::ShaderModule,
    pub(super) color: Option<wgpu::RenderPipeline>,
    pub(super) mask: Option<wgpu::RenderPipeline>,
    /// The banded variant (M6 N7), only for banded mesh particles.
    pub(super) banded: Option<wgpu::RenderPipeline>,
}

impl MeshPipelines {
    fn new(module: wgpu::ShaderModule) -> Self {
        Self { module, color: None, mask: None, banded: None }
    }

    pub(super) fn count(&self) -> u32 {
        u32::from(self.color.is_some()) + u32::from(self.mask.is_some()) + u32::from(self.banded.is_some())
    }

    /// Whether it holds the colour pipeline, and the mask's with `mask` and the banded variant with `banded`.
    fn holds(&self, mask: bool, banded: bool) -> bool {
        self.color.is_some() && (!mask || self.mask.is_some()) && (!banded || self.banded.is_some())
    }

    fn slot(&mut self, which: Which) -> &mut Option<wgpu::RenderPipeline> {
        match which {
            Which::Color => &mut self.color,
            Which::Mask => &mut self.mask,
            Which::Banded => &mut self.banded,
        }
    }

    /// The pipelines a frame or a load wants: the colour one, the mask's with `mask` and the banded with `banded`.
    fn wanted((mask, banded): (bool, bool)) -> Vec<Which> {
        let wanted = [(Which::Color, true), (Which::Mask, mask), (Which::Banded, banded)];
        wanted.into_iter().filter(|&(_, wanted)| wanted).map(|(which, _)| which).collect()
    }

    /// Drops the colour pipelines and returns which, as the sprites' `drop_colours`: the mask's takes no fog.
    fn drop_colours(&mut self) -> Vec<Which> {
        [Which::Color, Which::Banded].into_iter().filter(|&which| self.slot(which).take().is_some()).collect()
    }

    /// As the sprites' `refog` (M6 V17).
    fn refog(&mut self, builder: &MeshBuilder, ahead: Option<Self>, on: BuildOn) {
        let colours = self.drop_colours();
        if let Some(ahead) = ahead {
            self.adopt(ahead);
        }
        self.build_missing(builder, &colours, on);
    }

    /// Takes `warmed`'s pipelines where its own are missing.
    fn adopt(&mut self, warmed: Self) {
        self.color = self.color.take().or(warmed.color);
        self.mask = self.mask.take().or(warmed.mask);
        self.banded = self.banded.take().or(warmed.banded);
    }

    /// Builds each of `wanted`, unless built, where `on` says.
    fn build_missing(&mut self, builder: &MeshBuilder, wanted: &[Which], on: BuildOn) {
        let missing: Vec<Which> =
            wanted.iter().copied().filter(|&which| self.slot(which).is_none()).collect();
        if missing.is_empty() {
            return;
        }
        let module = &self.module;
        let builds = missing
            .iter()
            .map(|&which| {
                move || match which {
                    Which::Color => builder.color(module),
                    Which::Mask => builder.mask(module),
                    Which::Banded => builder.banded(module),
                }
            })
            .collect();
        for (&which, pipeline) in missing.iter().zip(on.run(builds)) {
            *self.slot(which) = Some(pipeline);
        }
    }
}

/// Groups 2 and 3's layouts.
#[derive(Debug)]
struct MeshLayouts {
    buffers: wgpu::BindGroupLayout,
    textures: wgpu::BindGroupLayout,
}

fn layouts(device: &wgpu::Device) -> MeshLayouts {
    use wgpu::ShaderStages as S;
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
    let buffers = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx mesh buffers"),
        entries: &[
            // The fragment stage's storage buffers are all taken (`frame.wgsl`).
            entry(
                0,
                S::VERTEX,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Storage { read_only: true },
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<GpuVfxMesh>() as u64),
                },
            ),
            entry(
                1,
                S::VERTEX_FRAGMENT,
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<GpuVfxMeshUniforms>() as u64),
                },
            ),
            entry(2, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
        ],
    });
    let textures = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("vfx mesh textures"),
        entries: &[
            entry(
                0,
                S::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
            ),
            entry(
                1,
                S::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
            ),
        ],
    });
    MeshLayouts { buffers, textures }
}

fn builder(maker: &VfxMaker) -> (MeshBuilder, MeshLayouts) {
    let layouts = layouts(&maker.device);
    let layout = maker.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("vfx mesh"),
        bind_group_layouts: &[
            Some(&maker.frame_layout),
            Some(&maker.view_layout),
            Some(&layouts.buffers),
            Some(&layouts.textures),
        ],
        immediate_size: 0,
    });
    let builder = MeshBuilder {
        device: maker.device.clone(),
        layout,
        samples: maker.samples,
        depth_format: maker.depth_format,
        after_resolve: maker.after_resolve,
        fog: maker.fog.clone(),
        builds: maker.builds.clone(),
    };
    (builder, layouts)
}

/// What a warm-up made of the meshes' first frame: all of it, or the pipelines missing.
#[derive(Debug)]
pub(crate) enum WarmedMeshes {
    Made(Box<MeshGpu>),
    Pipelines(MeshPipelines),
}

impl WarmedMeshes {
    pub(super) fn pipelines(self) -> MeshPipelines {
        match self {
            Self::Made(made) => made.pipelines,
            Self::Pipelines(pipelines) => pipelines,
        }
    }
}

/// Everything the meshes make when they're first drawn.
#[derive(Debug)]
pub(crate) struct MeshGpu {
    builder: MeshBuilder,
    pipelines: MeshPipelines,
    shapes: Shapes,
    meshes: GrowableBuffer,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    buffers_layout: wgpu::BindGroupLayout,
    buffers_group: wgpu::BindGroup,
    textures_layout: wgpu::BindGroupLayout,
    patterns: wgpu::TextureView,
    /// Group 3 with a 1×1 depth stand-in nothing reads: the main pass's draws.
    main_group: wgpu::BindGroup,
    /// Group 3 with the scene prepass's depth, the history pair's two.
    depth_groups: CachedBindGroup<2>,
}

fn buffers_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    meshes: &wgpu::Buffer,
    uniforms: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vfx mesh buffers"),
        layout,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: meshes.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: uniforms.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
        ],
    })
}

impl MeshGpu {
    fn new(
        maker: &VfxMaker,
        queue: &wgpu::Queue,
        builder: MeshBuilder,
        pipelines: MeshPipelines,
        layouts: MeshLayouts,
    ) -> Self {
        let device = &maker.device;
        let limit = device.limits().max_storage_buffer_binding_size;
        let capacity = INITIAL_MESHES * size_of::<GpuVfxMesh>() as u64;
        let meshes = GrowableBuffer::new(device, "vfx meshes", wgpu::BufferUsages::STORAGE, capacity, limit);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx mesh uniforms"),
            size: size_of::<GpuVfxMeshUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx mesh patterns"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let (shapes, patterns) = maker.meshes(queue);
        let stand_in = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("vfx mesh depth stand-in"),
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
            label: Some("vfx mesh textures"),
            layout: &layouts.textures,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&patterns) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&stand_in) },
            ],
        });
        let buffers_group = buffers_group(device, &layouts.buffers, meshes.buffer(), &uniforms, &sampler);
        Self {
            builder,
            pipelines,
            shapes,
            meshes,
            uniforms,
            sampler,
            buffers_layout: layouts.buffers,
            buffers_group,
            textures_layout: layouts.textures,
            patterns,
            main_group,
            depth_groups: CachedBindGroup::default(),
        }
    }
}

/// The frame's meshes' share of the effects ([`super::Vfx`] holds it, and what it needs to make its parts).
#[derive(Debug, Default)]
pub(crate) struct VfxMeshes {
    gpu: Option<Box<MeshGpu>>,
    /// This frame's meshes from back to front, their shapes, and their middles' view depths.
    packed: Vec<GpuVfxMesh>,
    shapes: Vec<VfxMeshShape>,
    depths: Vec<f32>,
    /// Each packed mesh's draw (M6 N7): whether it joins the run of the one before it, a particle of the same
    /// shape and light as it, and whether it's a banded particle.
    joins: Vec<bool>,
    banded: Vec<bool>,
    particle_flags: Vec<bool>,
    /// Of them, mesh particles (M6 N7).
    pub(super) particles: u32,
    /// The sort's keys, kept so a warm frame allocates nothing.
    order: Vec<(f32, u32)>,
    /// Meshes left out because they weren't finite or didn't fit the buffer's limit.
    pub(super) rejected: u32,
}

impl VfxMeshes {
    /// Makes what the first mesh needs and builds its pipelines (`mask` too, and with `banded` the banded variant,
    /// M6 N7) that aren't built yet.
    pub(super) fn build(
        &mut self,
        maker: &VfxMaker,
        queue: &wgpu::Queue,
        sources: &ShaderSources,
        (mask, banded): (bool, bool),
        on: BuildOn,
    ) {
        if self.gpu.is_none() {
            let (builder, layouts) = builder(maker);
            let module = shaders::module(&maker.device, Program::VfxMesh, sources);
            let pipelines = MeshPipelines::new(module);
            self.gpu = Some(Box::new(MeshGpu::new(maker, queue, builder, pipelines, layouts)));
        }
        let gpu = self.gpu.as_mut().expect("made above");
        gpu.pipelines.build_missing(&gpu.builder, &MeshPipelines::wanted((mask, banded)), on);
    }

    /// Whether a mesh or a load made its part.
    pub(super) fn made(&self) -> bool {
        self.gpu.is_some()
    }

    /// Takes the fog's constants (M6 V17), building its colour pipelines again: `ahead`'s, and the rest where `on` says.
    pub(super) fn refog(&mut self, fog: &FogConstants, ahead: Option<MeshPipelines>, on: BuildOn) {
        if let Some(gpu) = &mut self.gpu {
            gpu.builder.fog.clone_from(fog);
            gpu.pipelines.refog(&gpu.builder, ahead, on);
        }
    }

    /// Whether the color pipeline is built, and then whether the mask's is and the banded variant (M6 N7).
    pub(super) fn held(&self) -> Option<(bool, bool)> {
        self.gpu
            .as_ref()
            .filter(|gpu| gpu.pipelines.color.is_some())
            .map(|gpu| (gpu.pipelines.mask.is_some(), gpu.pipelines.banded.is_some()))
    }

    /// A warm-up's step: the mask's and the banded variant's `parts`, where the load wants meshes, and those built so
    /// far again where `maker`'s fog constants are new to them.
    pub(super) fn warm(
        &self,
        maker: VfxMaker,
        queue: &wgpu::Queue,
        parts: Option<(bool, bool)>,
        on: BuildOn,
    ) -> Option<Step<WarmedMeshes>> {
        if let Some(gpu) = &self.gpu {
            let refog = gpu.builder.fog != maker.fog;
            if !refog && parts.is_none_or(|(mask, banded)| gpu.pipelines.holds(mask, banded)) {
                return None;
            }
            let builder = MeshBuilder { fog: maker.fog, ..gpu.builder.clone() };
            let mut pipelines = gpu.pipelines.clone();
            return Some(Box::new(move |_, _| {
                let mut wanted = parts.map(MeshPipelines::wanted).unwrap_or_default();
                if refog {
                    let colours = pipelines.drop_colours();
                    wanted.extend(
                        colours.into_iter().filter(|which| !wanted.contains(which)).collect::<Vec<_>>(),
                    );
                }
                pipelines.build_missing(&builder, &wanted, on);
                WarmedMeshes::Pipelines(pipelines)
            }));
        }
        let (parts, queue) = (parts?, queue.clone());
        Some(Box::new(move |sources, _| {
            let (builder, layouts) = builder(&maker);
            let module = shaders::module(&maker.device, Program::VfxMesh, sources);
            let mut pipelines = MeshPipelines::new(module);
            pipelines.build_missing(&builder, &MeshPipelines::wanted(parts), on);
            WarmedMeshes::Made(Box::new(MeshGpu::new(&maker, &queue, builder, pipelines, layouts)))
        }))
    }

    pub(super) fn adopt(&mut self, warmed: WarmedMeshes) {
        match (warmed, &mut self.gpu) {
            (WarmedMeshes::Made(made), None) => self.gpu = Some(made),
            (warmed, Some(gpu)) => gpu.pipelines.adopt(warmed.pipelines()),
            (WarmedMeshes::Pipelines(_), None) => {}
        }
    }

    pub(super) fn pipelines(&self) -> u32 {
        self.gpu.as_ref().map_or(0, |gpu| gpu.pipelines.count())
    }

    pub(super) fn rebuild(&self) -> Option<Step<MeshPipelines>> {
        let gpu = self.gpu.as_ref()?;
        let builder = gpu.builder.clone();
        let pipelines = &gpu.pipelines;
        let (color, mask, banded) =
            (pipelines.color.is_some(), pipelines.mask.is_some(), pipelines.banded.is_some());
        Some(Box::new(move |sources, _cancel| {
            let module = shaders::module(&builder.device, Program::VfxMesh, sources);
            MeshPipelines {
                color: color.then(|| builder.color(&module)),
                mask: mask.then(|| builder.mask(&module)),
                banded: banded.then(|| builder.banded(&module)),
                module,
            }
        }))
    }

    pub(super) fn set_pipelines(&mut self, pipelines: MeshPipelines) {
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.pipelines = pipelines;
        }
    }

    /// Drops what binds the last frame's depth: a frame with no meshes keeps no view alive.
    pub(super) fn forget_depth(&mut self) {
        if let Some(gpu) = &mut self.gpu {
            gpu.depth_groups = CachedBindGroup::default();
        }
    }

    /// Clears the last frame's meshes.
    pub(super) fn clear(&mut self) {
        self.packed.clear();
        self.shapes.clear();
        self.depths.clear();
        self.joins.clear();
        self.banded.clear();
        self.particle_flags.clear();
        self.order.clear();
        self.particles = 0;
        self.rejected = 0;
    }

    /// Orders `meshes` and `particles` (M6 N7) back to front from `camera`, together, packs them and sizes their
    /// buffer. [`Self::build`] first. Ties keep the layers first, then the frame's order.
    pub(super) fn prepare(
        &mut self,
        (meshes, particles): (&[VfxMesh], &[VfxMeshParticle]),
        camera: &CameraData,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) {
        self.clear();
        let Some(gpu) = self.gpu.as_mut() else { return };
        let size = size_of::<GpuVfxMesh>() as u64;
        let room = gpu.meshes.max_items(size) as usize;
        let fits = &meshes[..meshes.len().min(room)];
        let particles_fit = &particles[..particles.len().min(room - fits.len())];
        let layers = fits.len() as u32;
        self.order.extend(
            fits.iter()
                .map(|mesh| mesh.position)
                .chain(particles_fit.iter().map(|particle| particle.position))
                .enumerate()
                .filter(|(_, position)| position.is_finite())
                .map(|(index, position)| (camera.view_depth(position), index as u32)),
        );
        // Ties keep the frame's order; unstable, so sorting never allocates.
        self.order.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        // The run the last packed particle is in: its shape and light.
        let mut run = None;
        for &(depth, index) in &self.order {
            let (packed, shape, banded) = match index.checked_sub(layers) {
                None => {
                    let mesh = &fits[index as usize];
                    (GpuVfxMesh::new(mesh), mesh.shape, None)
                }
                Some(particle) => {
                    let particle = &particles_fit[particle as usize];
                    (GpuVfxMesh::particle(particle), particle.shape, Some(particle.banded))
                }
            };
            let Some(packed) = packed else { continue };
            let this = banded.map(|banded| (shape, banded));
            self.packed.push(packed);
            self.shapes.push(shape);
            self.depths.push(depth);
            self.joins.push(this.is_some() && this == run);
            self.banded.push(banded == Some(true));
            self.particle_flags.push(this.is_some());
            self.particles += u32::from(this.is_some());
            run = this;
        }
        self.rejected = (meshes.len() + particles.len() - self.packed.len()) as u32;
        if gpu.meshes.reserve(device, queue, self.packed.len() as u64 * size, 0) {
            gpu.buffers_group =
                buffers_group(device, &gpu.buffers_layout, gpu.meshes.buffer(), &gpu.uniforms, &gpu.sampler);
        }
    }

    /// The meshes' view depths, back to front.
    pub(super) fn depths(&self) -> &[f32] {
        &self.depths
    }

    /// Whether each mesh, back to front, joins the run of the one before it (M6 N7).
    pub(super) fn joins(&self) -> &[bool] {
        &self.joins
    }

    /// The colour draw's runs of mesh particles among `steps` (M6 N7): an instanced call each.
    pub(super) fn particle_runs(&self, steps: &[ColorStep]) -> u32 {
        let particle = |mesh: u32| self.particle_flags.get(mesh as usize) == Some(&true);
        steps.iter().filter(|step| matches!(step, ColorStep::Meshes(run) if particle(run.start))).count()
            as u32
    }

    pub(super) fn count(&self) -> u32 {
        self.packed.len() as u32
    }

    pub(super) fn bytes(&self) -> u64 {
        (self.packed.len() * size_of::<GpuVfxMesh>()) as u64
    }

    /// This frame's upload and draws, `None` with no meshes to draw. `emissive` is 1 / exposure.
    pub(super) fn split_for_record(
        &mut self,
        target: (u32, u32),
        emissive: f32,
        after_resolve: bool,
        mask: bool,
    ) -> Option<(MeshUpload<'_>, MeshDraws<'_>)> {
        if self.packed.is_empty() {
            return None;
        }
        let gpu = self.gpu.as_mut()?;
        let color = gpu.pipelines.color.as_ref()?;
        let uniforms = GpuVfxMeshUniforms {
            target_size: [
                target.0 as f32,
                target.1 as f32,
                1.0 / target.0.max(1) as f32,
                1.0 / target.1.max(1) as f32,
            ],
            emissive,
            padding: [0.0; 3],
        };
        let upload = MeshUpload {
            uniforms,
            uniforms_buffer: &gpu.uniforms,
            meshes: &self.packed,
            buffer: gpu.meshes.buffer(),
        };
        let (shapes, runs) = (&self.shapes, Runs { joins: &self.joins, banded: &self.banded });
        let banded = gpu.pipelines.banded.as_ref();
        let main = MeshMain {
            color: (!after_resolve).then_some(MeshColor { color, banded }),
            mask: gpu.pipelines.mask.as_ref().filter(|_| mask),
            bind: MeshBind {
                buffers: &gpu.buffers_group,
                textures: &gpu.main_group,
                vertices: &gpu.shapes.vertices,
                indices: &gpu.shapes.indices,
                ranges: &gpu.shapes.ranges,
                shapes,
                runs,
            },
        };
        let after = after_resolve.then_some(MeshAfter {
            color: MeshColor { color, banded },
            textures_layout: &gpu.textures_layout,
            patterns: &gpu.patterns,
            depth_groups: &mut gpu.depth_groups,
            buffers: &gpu.buffers_group,
            vertices: &gpu.shapes.vertices,
            indices: &gpu.shapes.indices,
            ranges: &gpu.shapes.ranges,
            shapes,
            runs,
        });
        Some((upload, MeshDraws { main, after }))
    }
}

/// The meshes' uploads.
#[derive(Debug)]
pub(crate) struct MeshUpload<'a> {
    uniforms: GpuVfxMeshUniforms,
    uniforms_buffer: &'a wgpu::Buffer,
    meshes: &'a [GpuVfxMesh],
    buffer: &'a wgpu::Buffer,
}

impl MeshUpload<'_> {
    pub(super) fn write(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        buffer::stage(belt, encoder, self.uniforms_buffer, 0, bytemuck::bytes_of(&self.uniforms));
        buffer::stage(belt, encoder, self.buffer, 0, bytemuck::cast_slice(self.meshes));
    }
}

/// How the packed meshes draw (M6 N7): whether each joins the run of the one before it, and whether it's banded.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Runs<'a> {
    joins: &'a [bool],
    banded: &'a [bool],
}

/// What draws the meshes' colour: the layers' and unlit particles' pipeline, and banded particles' variant once
/// it's built (M6 N7).
#[derive(Clone, Copy, Debug)]
pub(crate) struct MeshColor<'a> {
    pub(super) color: &'a wgpu::RenderPipeline,
    pub(super) banded: Option<&'a wgpu::RenderPipeline>,
}

impl<'a> MeshColor<'a> {
    /// The pipeline the run starting at `first` draws through: a banded particle's the variant, if it's built.
    pub(super) fn for_run(&self, bind: &MeshBind<'_>, first: u32) -> (&'a wgpu::RenderPipeline, bool) {
        match self.banded {
            Some(banded) if bind.runs.banded[first as usize] => (banded, true),
            _ => (self.color, false),
        }
    }
}

/// What a pass binds to draw meshes: groups 2 and 3, the shapes' buffers, and each mesh's shape and run.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MeshBind<'a> {
    buffers: &'a wgpu::BindGroup,
    textures: &'a wgpu::BindGroup,
    vertices: &'a wgpu::Buffer,
    indices: &'a wgpu::Buffer,
    ranges: &'a [ShapeRange; VfxMeshShape::ALL.len()],
    shapes: &'a [VfxMeshShape],
    runs: Runs<'a>,
}

impl MeshBind<'_> {
    /// Binds `pipeline` and what it reads; groups 0 and 1 stay as they are.
    pub(super) fn bind(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(2, self.buffers, &[]);
        pass.set_bind_group(3, self.textures, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint16);
    }

    /// Draws the meshes of `run`, bound, all of one shape: one call of an instance each (one for a layer), and
    /// what it drew.
    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, run: Range<u32>) -> PassCounts {
        let range = self.ranges[self.shapes[run.start as usize].index()];
        let instances = run.len() as u32;
        pass.draw_indexed(range.indices.0..range.indices.1, range.base_vertex, run);
        PassCounts::call(instances, u64::from(range.indices.1 - range.indices.0) / 3)
    }

    /// Binds `pipeline` and draws every mesh, a run at a time: what they drew.
    pub(super) fn draw_all(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
    ) -> PassCounts {
        self.bind(pass, pipeline);
        let mut counts = PassCounts::default();
        let mut start = 0;
        for end in 1..=self.shapes.len() as u32 {
            if self.runs.joins.get(end as usize) != Some(&true) {
                counts = counts.plus(&self.draw(pass, start..end));
                start = end;
            }
        }
        counts
    }
}

/// The meshes' draws.
#[derive(Debug)]
pub(crate) struct MeshDraws<'a> {
    pub(super) main: MeshMain<'a>,
    pub(super) after: Option<MeshAfter<'a>>,
}

/// What ends the main pass: the mask where post reads it, and the color without temporal AA.
#[derive(Clone, Copy, Debug)]
pub(crate) struct MeshMain<'a> {
    pub(super) color: Option<MeshColor<'a>>,
    pub(super) mask: Option<&'a wgpu::RenderPipeline>,
    pub(super) bind: MeshBind<'a>,
}

/// What draws over temporal AA's resolve, its depth group made when the pass records.
#[derive(Debug)]
pub(crate) struct MeshAfter<'a> {
    pub(super) color: MeshColor<'a>,
    textures_layout: &'a wgpu::BindGroupLayout,
    patterns: &'a wgpu::TextureView,
    depth_groups: &'a mut CachedBindGroup<2>,
    buffers: &'a wgpu::BindGroup,
    vertices: &'a wgpu::Buffer,
    indices: &'a wgpu::Buffer,
    ranges: &'a [ShapeRange; VfxMeshShape::ALL.len()],
    shapes: &'a [VfxMeshShape],
    runs: Runs<'a>,
}

impl MeshAfter<'_> {
    /// What binds the meshes over `depth`, the scene prepass's.
    pub(super) fn bind(
        &mut self,
        device: &wgpu::Device,
        label: Option<&str>,
        depth: &wgpu::TextureView,
    ) -> MeshBind<'_> {
        let textures = self.depth_groups.get(device, label, self.textures_layout, &[self.patterns, depth]);
        MeshBind {
            buffers: self.buffers,
            textures,
            vertices: self.vertices,
            indices: self.indices,
            ranges: self.ranges,
            shapes: self.shapes,
            runs: self.runs,
        }
    }
}

/// A step of the color draw: a range of sprite and ribbon instances, or a run of meshes by their places back to
/// front: a layer alone, or mesh particles of one shape and light (M6 N7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ColorStep {
    Instances(Range<u32>),
    Meshes(Range<u32>),
}

/// Plans the color draw: `draws` (the sprites' and ribbons' ranges, `plan_color_draws`'s) with each mesh put
/// just before the first sprite nearer than its middle (see the module docs). `sprite_depths` are the drawn
/// sprites' view depths back to front, and `mesh_depths` the meshes'; a mesh that `joins` the one before it, with
/// no sprite between them, draws in its run (M6 N7). With no meshes the steps are the draws.
pub(super) fn plan_steps(
    draws: &[Range<u32>],
    sprite_depths: &[f32],
    (mesh_depths, joins): (&[f32], &[bool]),
    steps: &mut Vec<ColorStep>,
) {
    steps.clear();
    let push_mesh = |steps: &mut Vec<ColorStep>, mesh: usize| match steps.last_mut() {
        Some(ColorStep::Meshes(run)) if run.end as usize == mesh && joins.get(mesh) == Some(&true) => {
            run.end += 1
        }
        _ => steps.push(ColorStep::Meshes(mesh as u32..mesh as u32 + 1)),
    };
    let sprite_count = sprite_depths.len() as u32;
    // Where each mesh goes: before the sprite at this place.
    let before = |mesh: usize| sprite_depths.partition_point(|&depth| depth >= mesh_depths[mesh]) as u32;
    let push = |steps: &mut Vec<ColorStep>, range: Range<u32>| match steps.last_mut() {
        _ if range.is_empty() => {}
        Some(ColorStep::Instances(last)) if last.end == range.start => last.end = range.end,
        _ => steps.push(ColorStep::Instances(range)),
    };
    let mut mesh = 0;
    for range in draws {
        let mut start = range.start;
        let sprites_end = range.end.min(sprite_count);
        while start < sprites_end {
            while mesh < mesh_depths.len() && before(mesh) <= start {
                push_mesh(steps, mesh);
                mesh += 1;
            }
            let stop = if mesh < mesh_depths.len() { before(mesh).min(sprites_end) } else { sprites_end };
            push(steps, start..stop);
            start = stop;
        }
        push(steps, start.max(range.start)..range.end);
    }
    for mesh in mesh..mesh_depths.len() {
        push_mesh(steps, mesh);
    }
}

#[cfg(test)]
mod tests {
    use glam::{Quat, Vec2};
    use sapphire_look::{VfxErosion, VfxFlipbook};

    use super::*;

    fn mesh() -> VfxMesh {
        VfxMesh {
            shape: VfxMeshShape::Ring,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            color: Vec3::ONE,
            alpha: 1.0,
            additive: 1.0,
            soft: 0.1,
            fog: 1.0,
            pattern: VfxPattern::Streaks,
            tiling: Vec2::ONE,
            scroll: Vec2::ZERO,
            erosion: None,
            flipbook: None,
        }
    }

    #[test]
    fn a_large_sheet_holds_both_cells_even_when_the_frame_count_exceeds_u32() {
        let book = VfxFlipbook { columns: 65536, rows: 65536, frame: 32768, next: 1 << 31, blend: 0.5 };
        let packed = GpuVfxMesh::new(&VfxMesh { flipbook: Some(book), ..mesh() }).unwrap();
        assert_eq!(packed.cells, [0.5, 0.0, 0.0, 0.5]);
    }

    #[test]
    fn a_mesh_packs_its_cells_and_flags_and_bad_values_are_made_safe() {
        let book = VfxFlipbook { columns: 4, rows: 4, frame: 5, next: 6, blend: 0.25 };
        let erosion = VfxErosion {
            mask: VfxPattern::Noise,
            tiling: Vec2::new(2.0, 0.0),
            threshold: 3.0,
            edge: -1.0,
            edge_color: Vec3::splat(f32::INFINITY),
        };
        let packed = GpuVfxMesh::new(&VfxMesh {
            pattern: VfxPattern::Burst,
            flipbook: Some(book),
            erosion: Some(erosion),
            scroll: Vec2::new(1.25, f32::NAN),
            alpha: 2.0,
            ..mesh()
        })
        .expect("finite");
        assert_eq!(packed.flags, ERODES | FLIPBOOK);
        assert_eq!(packed.cells, [0.25, 0.25, 0.5, 0.25]);
        assert_eq!((packed.cell_size, packed.blend), ([0.25, 0.25], 0.25));
        assert_eq!((packed.threshold, packed.edge, packed.edge_color), (1.0, 0.0, [COLOR_MAX; 3]));
        assert_eq!((packed.mask, packed.mask_tiling), (VfxPattern::Noise.layer(), [2.0, 1.0]));
        assert_eq!((packed.scroll, packed.alpha), ([0.25, 0.0], 1.0));
        assert!(GpuVfxMesh::new(&VfxMesh { position: Vec3::NAN, ..mesh() }).is_none());
        assert!(
            GpuVfxMesh::new(&VfxMesh { rotation: Quat::from_xyzw(0.0, 0.0, 0.0, 0.0), ..mesh() }).is_none()
        );
    }

    #[test]
    fn the_patterns_are_every_layer_down_to_one_texel() {
        let patterns = generate_patterns(16);
        assert_eq!(patterns.len(), VfxPattern::ALL.len());
        assert!(patterns.iter().all(|mips| mips.len() == 5 && mips[4].len() == 1));
        assert!(patterns[VfxPattern::Solid.layer() as usize].iter().flatten().all(|&texel| texel == 255));
    }

    fn steps(draws: &[Range<u32>], sprites: &[f32], meshes: &[f32]) -> Vec<ColorStep> {
        runs(draws, sprites, meshes, &[])
    }

    fn runs(draws: &[Range<u32>], sprites: &[f32], meshes: &[f32], joins: &[bool]) -> Vec<ColorStep> {
        let mut steps = Vec::new();
        plan_steps(draws, sprites, (meshes, joins), &mut steps);
        steps
    }

    use ColorStep::Instances as I;

    #[allow(non_snake_case, reason = "the steps' shorthand, beside `I`")]
    fn M(mesh: u32) -> ColorStep {
        ColorStep::Meshes(mesh..mesh + 1)
    }

    #[test]
    fn with_no_meshes_the_steps_are_the_draws() {
        assert_eq!(
            steps(&[0..3, 5..6, 3..5, 6..9], &[9.0, 5.0, 4.0, 3.0, 2.0, 1.0], &[]),
            [I(0..3), I(5..6), I(3..5), I(6..9)]
        );
        assert_eq!(steps(std::slice::from_ref(&(0..10)), &[3.0, 2.0], &[]), [I(0..10)]);
    }

    #[test]
    fn a_mesh_draws_before_the_first_sprite_nearer_than_it() {
        // Sprites at 9, 5 and 1 metres, then four ribbon points; meshes at 12, 6, 6 and 0.5.
        let sprites = [9.0, 5.0, 1.0];
        assert_eq!(
            steps(std::slice::from_ref(&(0..7)), &sprites, &[12.0, 6.0, 6.0, 0.5]),
            [M(0), I(0..1), M(1), M(2), I(1..7), M(3)]
        );
        // A ribbon's stretch behind the second sprite keeps its place; the mesh goes after it.
        assert_eq!(
            steps(&[0..1, 4..5, 1..4, 5..7], &sprites, &[6.0]),
            [I(0..1), I(4..5), M(0), I(1..4), I(5..7)]
        );
        assert_eq!(steps(&[], &[], &[3.0, 1.0]), [M(0), M(1)]);
    }

    /// M6 N7: particles next to each other in the order, of one shape and light, draw as one call, broken by a
    /// sprite between them, by another shape or light, and never joined by a layer.
    #[test]
    fn mesh_particles_draw_in_runs_broken_by_sprites_and_layers() {
        // Meshes at 8, 7, 6 (a layer), 5, 4, 2 and 1 metres; a sprite at 3. Mesh 1 joins 0, 4 joins 3, 6 joins 5.
        let depths = [8.0, 7.0, 6.0, 5.0, 4.0, 2.0, 1.0];
        let joins = [false, true, false, false, true, true, true];
        assert_eq!(
            runs(std::slice::from_ref(&(0..1)), &[3.0], &depths, &joins),
            [ColorStep::Meshes(0..2), M(2), ColorStep::Meshes(3..5), I(0..1), ColorStep::Meshes(5..7)]
        );
        assert_eq!(runs(&[], &[], &depths[..2], &[false, true]), [ColorStep::Meshes(0..2)]);
    }

    /// M6 N7: a particle packs as a mesh of a solid pattern at its scale on every axis, under the world's fog,
    /// marked banded and solid as it is; one that isn't finite packs nothing.
    #[test]
    fn a_mesh_particle_packs_as_a_solid_mesh() {
        let particle = VfxMeshParticle {
            shape: VfxMeshShape::Shard,
            position: Vec3::new(1.0, 2.0, 3.0),
            rotation: Quat::IDENTITY,
            scale: 0.5,
            color: Vec3::ONE,
            alpha: 0.5,
            additive: 0.25,
            soft: 0.1,
            banded: true,
        };
        let packed = GpuVfxMesh::particle(&particle).expect("finite");
        assert_eq!(packed.flags, PARTICLE | BANDED | SOLID);
        assert_eq!((packed.pattern, packed.fog, packed.alpha), (VfxPattern::Solid.layer(), 1.0, 0.5));
        assert_eq!(packed.world_from_local[0][0], 0.5);
        assert_eq!(packed.world_from_local[3], [1.0, 2.0, 3.0, 1.0]);
        let petal = VfxMeshParticle { shape: VfxMeshShape::Petal, banded: false, ..particle };
        assert_eq!(GpuVfxMesh::particle(&petal).expect("finite").flags, PARTICLE, "a particle all the same");
        assert!(GpuVfxMesh::particle(&VfxMeshParticle { position: Vec3::NAN, ..particle }).is_none());
    }
}
