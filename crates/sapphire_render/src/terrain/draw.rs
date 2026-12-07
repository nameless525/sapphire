//! Terrain in a frame (see the [module docs](super#drawing)): a zone's tiles as the GPU reads them, and each
//! frame's patches as instances of one quarter-patch mesh.
//!
//! [`TerrainFrame`] is the CPU half: the tiles, the quadtree and the pages, and each frame's selection as
//! [`QuarterInstance`]s, a quarter of a patch each, with the frame's [`TerrainStats`]. [`TerrainGpu`] is the
//! GPU half: group 2 of every terrain pipeline (`terrain_fetch.wgsl`'s bindings 2 to 5: the uniforms, the page
//! array, the coarse map and the page table), the instance buffer and the quarter's index buffer, which it
//! fills from a [`TerrainFrame`] and draws with whichever pipeline the pass binds.

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use sapphire_math::Frustum;
use sapphire_rhi::wgpu;

use crate::counts::PassCounts;

use super::{
    GpuTerrain, Pages, Quadtree, Selection, TerrainError, TerrainSettings, TerrainShape, TerrainStats,
};

/// The most layers the plain shading colours: the control map's base names one of eight.
pub const MAX_LAYERS: usize = 8;

/// A square's two triangles, as `[i, j]` offsets from its −X −Z sample: cut on its −X −Z to +X +Z diagonal,
/// counter-clockwise seen from above, as `sapphire_zone::terrain::SQUARE_TRIANGLES` cuts the collision world's
/// and the navmesh's (a test holds the two equal).
pub const SQUARE_TRIANGLES: [[[u32; 2]; 3]; 2] = [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]];

/// One cell's tile as the renderer draws it: its heights and its control map, `side × side` each, row after row
/// along +Z (`sapphire_zone::terrain::TileFile`'s channels of the same names).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerrainTile {
    pub heights: Vec<u16>,
    pub control: Vec<u32>,
}

/// A zone's terrain, for [`Renderer::set_terrain`](crate::Renderer::set_terrain): where it lies, every cell's
/// tile and each ground layer's plain colour.
#[derive(Clone, Debug, PartialEq)]
pub struct TerrainTiles {
    pub shape: TerrainShape,
    /// Each cell's tile, row after row along +Z from [`TerrainShape::first`]: `cells[0] × cells[1]` of them.
    pub tiles: Vec<TerrainTile>,
    /// Each layer's plain colour, linear RGB, in the zone's layer table's order: at most [`MAX_LAYERS`].
    pub layers: Vec<[f32; 3]>,
}

impl TerrainTiles {
    /// The tile of the cell `cell` cells from the first.
    #[must_use]
    pub fn tile(&self, cell: [u32; 2]) -> &TerrainTile {
        &self.tiles[(cell[1] * self.shape.cells[0] + cell[0]) as usize]
    }

    /// Checks every tile is its side's and the layers fit.
    fn validate(&self) -> Result<(), TerrainError> {
        self.shape.validate()?;
        let [across, along] = self.shape.cells;
        let expected = (self.shape.side() * self.shape.side()) as usize;
        if self.tiles.len() != (across * along) as usize {
            return Err(TerrainError::Tiles { found: self.tiles.len(), expected: (across * along) as usize });
        }
        for (index, tile) in self.tiles.iter().enumerate() {
            let found = tile.heights.len().max(tile.control.len());
            if tile.heights.len() != expected || tile.control.len() != expected {
                let cell = [index as u32 % across, index as u32 / across];
                let [x, z] = [0, 1].map(|axis| self.shape.first[axis] + cell[axis] as i32);
                return Err(TerrainError::Tile { x, z, found, expected });
            }
        }
        if self.layers.is_empty() || self.layers.len() > MAX_LAYERS {
            return Err(TerrainError::Layers(self.layers.len()));
        }
        Ok(())
    }
}

/// What group 2 of every terrain pipeline holds in its uniforms (WGSL `TerrainDraw` in
/// `shaders/terrain_fetch.wgsl`, 336 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuTerrainDraw {
    pub terrain: GpuTerrain,
    /// Squares a quarter has a side, the first level the coarse map serves, a tile's samples a side, cells
    /// along X.
    pub sizes: [u32; 4],
    /// Cells along Z, the layers' count, 0, 0.
    pub cells: [u32; 4],
    /// Each layer's plain colour, `[r, g, b, 0]`.
    pub layers: [[f32; 4]; MAX_LAYERS],
}

/// One instanced draw of the quarter mesh: its node's −X −Z sample, its level and which quarter (`x + 2 z`).
pub(crate) type QuarterInstance = [u32; 4];

/// The CPU half of terrain's drawing (see the [module docs](crate::terrain)).
#[derive(Clone, Debug)]
pub struct TerrainFrame {
    tiles: TerrainTiles,
    tree: Quadtree,
    pages: Pages,
    selection: Selection,
    instances: Vec<QuarterInstance>,
    eye: [f32; 2],
    stats: TerrainStats,
}

impl TerrainFrame {
    /// The quadtree and pages over `tiles` on `settings`: refused when a tile isn't its side's, the layers don't
    /// fit, or the tier's pages can't hold what an eye can reach.
    pub fn new(tiles: TerrainTiles, settings: TerrainSettings) -> Result<Self, TerrainError> {
        tiles.validate()?;
        let tree = Quadtree::new(tiles.shape, settings, |cell| tiles.tile(cell).heights.as_slice())?;
        let pages = Pages::new(tiles.shape, &settings)?;
        Ok(Self {
            tiles,
            tree,
            pages,
            selection: Selection::default(),
            instances: Vec::new(),
            eye: [0.0; 2],
            stats: TerrainStats::default(),
        })
    }

    #[must_use]
    pub fn tree(&self) -> &Quadtree {
        &self.tree
    }

    #[must_use]
    pub fn shape(&self) -> &TerrainShape {
        &self.tiles.shape
    }

    /// Squares a quarter of a patch has a side.
    #[must_use]
    pub fn quarter_squares(&self) -> u32 {
        self.tree.settings().patch / 2
    }

    /// The quarter mesh's indices for `squares` squares a side: its vertices numbered row after row along +Z,
    /// `squares + 1` a row, each square cut into [`SQUARE_TRIANGLES`].
    #[must_use]
    pub fn quarter_indices(squares: u32) -> Vec<u32> {
        let row = squares + 1;
        let vertex = |[i, j]: [u32; 2]| j * row + i;
        let mut indices = Vec::with_capacity((squares * squares * 6) as usize);
        for j in 0..squares {
            for i in 0..squares {
                for triangle in SQUARE_TRIANGLES {
                    indices.extend(triangle.map(|[di, dj]| vertex([i + di, j + dj])));
                }
            }
        }
        indices
    }

    /// The coarse map's size, `[x, z]`: every `2^coarse_level`th sample and the last.
    #[must_use]
    pub fn coarse_size(&self) -> [u32; 2] {
        let step = 1u32 << self.tree.settings().coarse_level;
        self.tiles.shape.samples().map(|samples| (samples - 1).div_ceil(step) + 1)
    }

    /// The sample `[i, j]`'s texel: its height and its control map's low 16 bits.
    fn texel(&self, sample: [u32; 2]) -> [u16; 2] {
        let (cell, local) = self.tiles.shape.locate(sample);
        let tile = self.tiles.tile(cell);
        let index = (local[1] * self.tiles.shape.side() + local[0]) as usize;
        [tile.heights[index], tile.control[index] as u16]
    }

    /// The coarse map's texels, row after row along +Z: texel `k` holds sample `k × 2^coarse_level`, the last
    /// the terrain's last sample.
    #[must_use]
    pub fn coarse_texels(&self) -> Vec<[u16; 2]> {
        let step = 1u32 << self.tree.settings().coarse_level;
        let last = self.tiles.shape.samples().map(|samples| samples - 1);
        let [width, depth] = self.coarse_size();
        (0..depth)
            .flat_map(|k| (0..width).map(move |i| [i, k]))
            .map(|[i, k]| self.texel([(i * step).min(last[0]), (k * step).min(last[1])]))
            .collect()
    }

    /// The page of the cell `cell` cells from the first: its tile's texels, row after row along +Z.
    #[must_use]
    pub fn page_texels(&self, cell: [u32; 2]) -> Vec<[u16; 2]> {
        let tile = self.tiles.tile(cell);
        tile.heights.iter().zip(&tile.control).map(|(&height, &control)| [height, control as u16]).collect()
    }

    /// The page slots, which the page array holds.
    #[must_use]
    pub fn page_slots(&self) -> u32 {
        self.pages.slots()
    }

    /// Each cell's slot, row after row along +Z, or [`NO_PAGE`](super::NO_PAGE).
    #[must_use]
    pub fn table(&self) -> &[u32] {
        self.pages.table()
    }

    /// A frame's CPU half for a view at `eye` (world `[x, y, z]`) within `frustum`: the tiles it reaches made
    /// resident (returned, each slot and the cell it now holds, for the caller to upload before the frame
    /// draws), its patches chosen and laid out as quarters, and the frame's counters.
    pub fn prepare(&mut self, eye: [f32; 3], frustum: Option<&Frustum>) -> Vec<(u32, [u32; 2])> {
        let stopwatch = sapphire_time::Stopwatch::start();
        self.eye = [eye[0], eye[2]];
        let uploads = self.pages.follow(self.eye).to_vec();
        self.tree.select(eye, frustum, 0, &mut self.selection);
        self.instances.clear();
        quarters(&self.selection, &mut self.instances);
        self.stats = TerrainStats {
            patches: self.selection.by_level(),
            pages_resident: self.pages.resident(),
            pages_uploaded: uploads.len() as u32,
            quadtree_us: stopwatch.elapsed().as_micros().min(u128::from(u32::MAX)) as u32,
        };
        uploads
    }

    /// The last prepared frame's quarters.
    #[must_use]
    pub(crate) fn instances(&self) -> &[QuarterInstance] {
        &self.instances
    }

    /// The last prepared frame's patches.
    #[must_use]
    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// The last prepared frame's counters.
    #[must_use]
    pub fn stats(&self) -> TerrainStats {
        self.stats
    }

    /// The uniforms for the last prepared frame's eye.
    #[must_use]
    pub(crate) fn uniforms(&self) -> GpuTerrainDraw {
        let shape = &self.tiles.shape;
        let mut layers = [[0.0; 4]; MAX_LAYERS];
        for (slot, [r, g, b]) in layers.iter_mut().zip(&self.tiles.layers) {
            *slot = [*r, *g, *b, 0.0];
        }
        GpuTerrainDraw {
            terrain: self.tree.gpu(self.eye),
            sizes: [self.quarter_squares(), self.tree.settings().coarse_level, shape.side(), shape.cells[0]],
            cells: [shape.cells[1], self.tiles.layers.len() as u32, 0, 0],
            layers,
        }
    }
}

/// `selection`'s patches as quarters, into `out`: a whole patch is its four.
fn quarters(selection: &Selection, out: &mut Vec<QuarterInstance>) {
    for patch in selection.patches() {
        for quarter in 0..4 {
            if patch.quarters & (1 << quarter) != 0 {
                out.push([patch.base[0], patch.base[1], u32::from(patch.level), quarter]);
            }
        }
    }
}

/// Group 2's bindings in every terrain pipeline (`terrain_fetch.wgsl`).
const UNIFORMS_BINDING: u32 = 2;
const PAGES_BINDING: u32 = 3;
const COARSE_BINDING: u32 = 4;
const TABLE_BINDING: u32 = 5;

/// The texels the page array and the coarse map hold: the height and the control map's low 16 bits.
const TEXEL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Uint;

/// The quarter instances' vertex buffer layout: `@location(0)`, four `u32`s an instance.
pub(crate) const INSTANCE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<QuarterInstance>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &[wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Uint32x4,
        offset: 0,
        shader_location: 0,
    }],
};

/// The GPU half of terrain's drawing (see the [module docs](crate::terrain)).
#[derive(Debug)]
pub(crate) struct TerrainGpu {
    group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    uniforms: wgpu::Buffer,
    pages: wgpu::Texture,
    table: wgpu::Texture,
    indices: wgpu::Buffer,
    index_count: u32,
    instances: wgpu::Buffer,
    instance_count: u32,
}

impl TerrainGpu {
    /// Group 2's layout: the uniforms in both stages, the textures in both (the fragment stage reads the
    /// layers).
    pub(crate) fn group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        let stages = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let texture = |binding, dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: stages,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: dimension,
                multisampled: false,
            },
            count: None,
        };
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: UNIFORMS_BINDING,
                    visibility: stages,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(size_of::<GpuTerrainDraw>() as u64),
                    },
                    count: None,
                },
                texture(PAGES_BINDING, wgpu::TextureViewDimension::D2Array),
                texture(COARSE_BINDING, wgpu::TextureViewDimension::D2),
                texture(TABLE_BINDING, wgpu::TextureViewDimension::D2),
            ],
        })
    }

    /// The textures and buffers for `frame`'s terrain, the coarse map uploaded: refused when its pages are
    /// more layers than the device's texture arrays hold, or its coarse map or table wider than its 2D textures.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &TerrainFrame,
    ) -> Result<Self, TerrainError> {
        let limits = device.limits();
        let side = frame.shape().side();
        let coarse = frame.coarse_size();
        let cells = frame.shape().cells;
        let slots = frame.page_slots();
        let too_large = slots > limits.max_texture_array_layers
            || side > limits.max_texture_dimension_2d
            || coarse.iter().chain(&cells).any(|&size| size > limits.max_texture_dimension_2d);
        if too_large {
            return Err(TerrainError::Device { slots, coarse, cells });
        }
        let texture = |label, size: [u32; 3], format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: size[2] },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let pages = texture("terrain pages", [side, side, slots], TEXEL_FORMAT);
        let coarse_map = texture("terrain coarse map", [coarse[0], coarse[1], 1], TEXEL_FORMAT);
        let table = texture("terrain page table", [cells[0], cells[1], 1], wgpu::TextureFormat::R32Uint);
        write_texels(queue, &coarse_map, 0, coarse, bytemuck::cast_slice(&frame.coarse_texels()));
        write_texels(queue, &table, 0, cells, bytemuck::cast_slice(frame.table()));
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain uniforms"),
            size: size_of::<GpuTerrainDraw>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let quarter = TerrainFrame::quarter_indices(frame.quarter_squares());
        let indices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain quarter indices"),
            size: size_of_val(quarter.as_slice()) as u64,
            usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&indices, 0, bytemuck::cast_slice(&quarter));
        let group_layout = Self::group_layout(device);
        let view = |texture: &wgpu::Texture, dimension| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dimension),
                ..Default::default()
            })
        };
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain"),
            layout: &group_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: UNIFORMS_BINDING, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: PAGES_BINDING,
                    resource: wgpu::BindingResource::TextureView(&view(
                        &pages,
                        wgpu::TextureViewDimension::D2Array,
                    )),
                },
                wgpu::BindGroupEntry {
                    binding: COARSE_BINDING,
                    resource: wgpu::BindingResource::TextureView(&view(
                        &coarse_map,
                        wgpu::TextureViewDimension::D2,
                    )),
                },
                wgpu::BindGroupEntry {
                    binding: TABLE_BINDING,
                    resource: wgpu::BindingResource::TextureView(&view(
                        &table,
                        wgpu::TextureViewDimension::D2,
                    )),
                },
            ],
        });
        Ok(Self {
            group_layout,
            bind_group,
            uniforms,
            pages,
            table,
            indices,
            index_count: quarter.len() as u32,
            instances: instance_buffer(device, 256),
            instance_count: 0,
        })
    }

    pub(crate) fn bind_group_layout(&self) -> &wgpu::BindGroupLayout {
        &self.group_layout
    }

    /// Copies in the last [`TerrainFrame::prepare`]'s pages (`uploads`), table, uniforms and quarters.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &TerrainFrame,
        uploads: &[(u32, [u32; 2])],
    ) {
        let side = frame.shape().side();
        for &(slot, cell) in uploads {
            write_texels(
                queue,
                &self.pages,
                slot,
                [side, side],
                bytemuck::cast_slice(&frame.page_texels(cell)),
            );
        }
        if !uploads.is_empty() {
            write_texels(queue, &self.table, 0, frame.shape().cells, bytemuck::cast_slice(frame.table()));
        }
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&frame.uniforms()));
        let instances = frame.instances();
        let bytes = size_of_val(instances) as u64;
        if bytes > self.instances.size() {
            self.instances = instance_buffer(device, instances.len().next_power_of_two());
        }
        if !instances.is_empty() {
            queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(instances));
        }
        self.instance_count = instances.len() as u32;
    }

    /// Draws every quarter through the pipeline `pass` has bound, its group 2 bound here.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.instance_count == 0 {
            return;
        }
        pass.set_bind_group(2, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..self.instance_count);
    }

    /// What [`Self::draw`] submits: one call of a quarter's triangles per quarter.
    pub(crate) fn counts(&self) -> PassCounts {
        if self.instance_count == 0 {
            return PassCounts::default();
        }
        PassCounts::call(self.instance_count, u64::from(self.index_count / 3))
    }
}

fn instance_buffer(device: &wgpu::Device, instances: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("terrain quarters"),
        size: (instances.max(1) * size_of::<QuarterInstance>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Writes `bytes`, `size` texels of 4 bytes, into layer `layer` of `texture`.
fn write_texels(queue: &wgpu::Queue, texture: &wgpu::Texture, layer: u32, size: [u32; 2], bytes: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x: 0, y: 0, z: layer },
            aspect: wgpu::TextureAspect::All,
        },
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0] * 4),
            rows_per_image: Some(size[1]),
        },
        wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
    );
}

/// Terrain as a renderer draws it (`Renderer::set_terrain`): the CPU half, the GPU half and the pipelines, built
/// with the mesh pipelines' `ambient` constants (built again when those move: a probe grid arrived).
#[derive(Debug)]
pub(crate) struct TerrainDraw {
    pub frame: TerrainFrame,
    pub gpu: TerrainGpu,
    pub pipelines: crate::pipelines::TerrainPipelines,
    pub ambient: Vec<(&'static str, f64)>,
}

impl TerrainDraw {
    /// The CPU half for a frame seen from `eye` within `frustum`, its pages and quarters copied in.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        eye: [f32; 3],
        frustum: &Frustum,
    ) -> TerrainStats {
        let uploads = self.frame.prepare(eye, Some(frustum));
        self.gpu.upload(device, queue, &self.frame, &uploads);
        self.frame.stats()
    }

    /// Draws the prepared frame's quarters through `pipeline`, its group 2 bound here.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline) {
        pass.set_pipeline(pipeline);
        self.gpu.draw(pass);
    }

    /// What [`Self::draw`] submits.
    pub(crate) fn counts(&self) -> PassCounts {
        self.gpu.counts()
    }
}
