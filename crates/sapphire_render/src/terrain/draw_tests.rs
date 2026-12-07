//! Terrain's drawing (`draw.rs`, `shaders/terrain_fetch.wgsl`): the CPU half's quarters, maps and refusals, and
//! on the GPU the fetch drawn through a view of the test's own: rasterised from oblique views it leaves no gap
//! where patches of neighbouring levels meet, and drawn from straight above it stands every vertex at the
//! model's height within the decode's precision.

use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

use glam::camera::rh::{proj::directx, view::look_to_mat4};
use sapphire_math::{Mat4, Vec3};
use sapphire_rhi::wgpu;

use super::tests::{SETTINGS, SHAPE, corners, eyes, raw, tiles};
use super::*;
use crate::shaders::ShaderFile;

/// The test terrain's tiles, a plain control map naming a layer by cell.
fn terrain() -> TerrainTiles {
    let heights = tiles(&SHAPE, raw);
    let tiles = heights
        .into_iter()
        .enumerate()
        .map(|(index, heights)| TerrainTile { control: vec![index as u32 % 3; heights.len()], heights })
        .collect();
    TerrainTiles { shape: SHAPE, tiles, layers: vec![[0.3, 0.5, 0.2], [0.5, 0.4, 0.3], [0.6, 0.6, 0.6]] }
}

fn frame() -> TerrainFrame {
    TerrainFrame::new(terrain(), SETTINGS).expect("the test terrain draws")
}

#[test]
fn a_square_is_cut_as_the_zone_cuts_it_and_a_quarter_is_its_squares() {
    assert_eq!(SQUARE_TRIANGLES, sapphire_zone::terrain::SQUARE_TRIANGLES);
    let indices = TerrainFrame::quarter_indices(4);
    assert_eq!(indices.len(), 4 * 4 * 6);
    // Square (1, 2)'s two triangles, on a row of five vertices.
    let at = |i: u32, j: u32| j * 5 + i;
    let square = (2 * 4 + 1) * 6;
    assert_eq!(indices[square..square + 6], [at(1, 2), at(1, 3), at(2, 3), at(1, 2), at(2, 3), at(2, 2)]);
}

#[test]
fn a_frame_draws_each_selected_quarter_once_and_counts_its_patches() {
    let mut frame = frame();
    for eye in eyes() {
        frame.prepare(eye, None);
        let selection = frame.selection();
        let quarters: u32 = selection.patches().iter().map(|patch| patch.quarters.count_ones()).sum();
        assert_eq!(frame.instances().len() as u32, quarters);
        let squares = frame.quarter_squares();
        assert_eq!(corners(frame.tree(), selection).len() as u32, quarters * squares * squares * 2);
        let stats = frame.stats();
        assert_eq!(stats.patches, selection.by_level());
        assert_eq!(
            stats.pages_resident,
            frame.table().iter().filter(|&&slot| slot != NO_PAGE).count() as u32
        );
    }
    // The first frame uploads what it reaches; standing still uploads nothing more.
    let eye = [0.0, 20.0, 0.0];
    frame.prepare([500.0, 20.0, 500.0], None);
    let first = frame.prepare(eye, None).len() as u32;
    assert!(first > 0 && first == frame.stats().pages_uploaded);
    assert!(frame.prepare(eye, None).is_empty());
    assert_eq!(frame.stats().pages_uploaded, 0);
}

#[test]
fn the_coarse_map_holds_every_coarse_sample_and_the_last() {
    // Five cells of 32 m at 1 m are 161 samples, and every fourth with the last is 41 texels: 160 is a
    // multiple of 4. Three cells of 24 m (73 samples) at a coarse step of 4 leave the last off the grid.
    let frame = frame();
    let [width, depth] = frame.coarse_size();
    assert_eq!([width, depth], [33, 25]);
    let texels = frame.coarse_texels();
    let terrain = terrain();
    let at = |sample: [u32; 2]| {
        let (cell, local) = SHAPE.locate(sample);
        terrain.tile(cell).heights[(local[1] * SHAPE.side() + local[0]) as usize]
    };
    for k in 0..depth {
        for i in 0..width {
            assert_eq!(texels[(k * width + i) as usize][0], at([i * 4, k * 4]), "({i}, {k})");
        }
    }
    let odd = TerrainShape { cells: [3, 1], cell_size: 24.0, ..SHAPE };
    let tiles = TerrainTiles {
        shape: odd,
        tiles: tiles(&odd, raw)
            .into_iter()
            .map(|heights| TerrainTile { control: vec![0; heights.len()], heights })
            .collect(),
        layers: vec![[1.0; 3]],
    };
    let frame = TerrainFrame::new(tiles, SETTINGS).expect("draws");
    assert_eq!(frame.coarse_size(), [19, 7]);
    let texels = frame.coarse_texels();
    assert_eq!(texels[18][0], raw([72, 0]), "the last column holds the last sample");
    assert_eq!(texels[6 * 19][0], raw([0, 24]), "the last row too");
}

#[test]
fn a_terrain_it_cant_draw_is_refused() {
    let mut short = terrain();
    short.tiles.pop();
    assert!(matches!(
        TerrainFrame::new(short, SETTINGS),
        Err(TerrainError::Tiles { found: 11, expected: 12 })
    ));
    let mut torn = terrain();
    torn.tiles[5].control.pop();
    assert!(matches!(TerrainFrame::new(torn, SETTINGS), Err(TerrainError::Tile { x: -1, z: 0, .. })));
    for layers in [0, MAX_LAYERS + 1] {
        let colours = TerrainTiles { layers: vec![[0.5; 3]; layers], ..terrain() };
        assert!(
            matches!(TerrainFrame::new(colours, SETTINGS), Err(TerrainError::Layers(found)) if found == layers)
        );
    }
}

/// A device, as the shader tests make one.
fn gpu() -> sapphire_rhi::GpuContext {
    use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device")
}

/// The fetch drawn through a matrix of the test's own, writing each pixel's world height.
const TEST_WGSL: &str = "
@group(0) @binding(0) var<uniform> test_clip_from_world: mat4x4<f32>;
struct TestVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) height: f32,
}
@vertex
fn vs_test(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TestVaryings {
    let vertex = terrain_vertex(index, instance);
    return TestVaryings(test_clip_from_world * vec4<f32>(vertex.position, 1.0), vertex.position.y);
}
@fragment
fn fs_test(in: TestVaryings) -> @location(0) vec4<f32> {
    return vec4<f32>(in.height, 1.0, 0.0, 1.0);
}
struct TestPoint {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) height: f32,
}
// Each vertex as a point carrying its own height unblended, clipped away unless it stands on a sample.
@vertex
fn vs_test_points(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TestPoint {
    let vertex = terrain_vertex(index, instance);
    let terrain = terrain_draw.terrain;
    let at = (vertex.position.xz - terrain.corner) / terrain.spacing;
    var clip = test_clip_from_world * vec4<f32>(vertex.position, 1.0);
    if any(fract(at) != vec2<f32>(0.0)) {
        clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
    }
    return TestPoint(clip, vertex.position.y);
}
@fragment
fn fs_test_points(in: TestPoint) -> @location(0) vec4<f32> {
    return vec4<f32>(in.height, 1.0, 0.0, 1.0);
}
";

/// A target `size` pixels a side and what draws a frame's terrain into it.
struct Raster {
    gpu: sapphire_rhi::GpuContext,
    terrain: TerrainGpu,
    pipeline: wgpu::RenderPipeline,
    view_buffer: wgpu::Buffer,
    view_group: wgpu::BindGroup,
    target: wgpu::Texture,
    depth: wgpu::Texture,
    read: wgpu::Buffer,
    size: [u32; 2],
}

const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg32Float;

impl Raster {
    /// Triangles, or with `points` each vertex standing on a sample as a point.
    fn new(frame: &TerrainFrame, size: [u32; 2], points: bool) -> Self {
        let gpu = gpu();
        let device = gpu.device();
        let group_layout = TerrainGpu::group_layout(device);
        let terrain = TerrainGpu::new(device, gpu.queue(), frame, &group_layout).expect("fits");
        let source =
            [ShaderFile::Terrain.compiled_in(), ShaderFile::TerrainFetch.compiled_in(), TEST_WGSL].join("\n");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("terrain test"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let view_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let empty =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: None, entries: &[] });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&view_layout), Some(&empty), Some(&group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("terrain test"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(if points { "vs_test_points" } else { "vs_test" }),
                compilation_options: Default::default(),
                buffers: &[Some(INSTANCE_LAYOUT)],
            },
            // Both sides: a crack is any ray that crosses no triangle, whichever way it faces.
            primitive: wgpu::PrimitiveState {
                topology: if points {
                    wgpu::PrimitiveTopology::PointList
                } else {
                    wgpu::PrimitiveTopology::TriangleList
                },
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(if points { "fs_test_points" } else { "fs_test" }),
                compilation_options: Default::default(),
                targets: &[Some(TARGET_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<Mat4>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &view_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: view_buffer.as_entire_binding() }],
        });
        let texture = |format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let target =
            texture(TARGET_FORMAT, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let depth = texture(wgpu::TextureFormat::Depth32Float, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(Self::row_bytes(size[0]) * size[1]),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { gpu, terrain, pipeline, view_buffer, view_group, target, depth, read, size }
    }

    fn row_bytes(width: u32) -> u32 {
        (width * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
    }

    /// Draws `frame`'s last prepared quarters (`uploads` its pages) through `clip_from_world`: each pixel's
    /// height and whether any triangle covers it, row after row from the top.
    fn draw(
        &mut self,
        frame: &TerrainFrame,
        uploads: &[(u32, [u32; 2])],
        clip_from_world: Mat4,
    ) -> Vec<[f32; 2]> {
        let (device, queue) = (self.gpu.device().clone(), self.gpu.queue().clone());
        self.terrain.upload(&device, &queue, frame, uploads);
        queue.write_buffer(&self.view_buffer, 0, bytemuck::cast_slice(&clip_from_world.to_cols_array()));
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let target = self.target.create_view(&Default::default());
            let depth = self.depth.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.view_group, &[]);
            self.terrain.draw(&mut pass);
        }
        let row = Self::row_bytes(self.size[0]);
        encoder.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: self.size[0], height: self.size[1], depth_or_array_layers: 1 },
        );
        queue.submit([encoder.finish()]);
        self.read.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let pixels = {
            let mapped = self.read.get_mapped_range(..).expect("mapped");
            (mapped.chunks(row as usize))
                .flat_map(|line| {
                    bytemuck::pod_collect_to_vec::<u8, [f32; 2]>(&line[..self.size[0] as usize * 8])
                })
                .collect()
        };
        self.read.unmap();
        pixels
    }
}

/// The levels `L` at which a level-`L` quarter of `frame`'s selection shares a stretch of edge with a
/// level-`L + 1` one: the borders the morph must close.
fn borders(frame: &TerrainFrame) -> BTreeSet<u8> {
    let half = frame.quarter_squares();
    let rectangles: Vec<(u8, [[u32; 2]; 2])> = (frame.instances().iter())
        .map(|&[x, z, level, quarter]| {
            let side = half << level;
            let low = [x + (quarter & 1) * side, z + (quarter >> 1) * side];
            (level as u8, [low, low.map(|value| value + side)])
        })
        .collect();
    let mut found = BTreeSet::new();
    for (level, [low, high]) in &rectangles {
        for (other, [other_low, other_high]) in &rectangles {
            if *other != level + 1 {
                continue;
            }
            let meets = (0..2).any(|axis| {
                let across = 1 - axis;
                let touch = high[axis] == other_low[axis] || low[axis] == other_high[axis];
                touch && low[across].max(other_low[across]) < high[across].min(other_high[across])
            });
            if meets {
                found.insert(*level);
            }
        }
    }
    found
}

#[test]
#[ignore = "needs a GPU"]
fn patches_of_neighbouring_levels_raster_with_no_gap_between_them() {
    // Seen along a fixed slant with no roll, a screen column is a vertical slice of the ground, and a sheet
    // over a rectangle crosses a slice's parallel rays in one run: a ray crosses it wherever its height above the
    // slice's line spans the ray's. So a covered pixel above and below an uncovered one in a column is a gap in
    // the drawn surface. Folded triangles cover nothing and need cover nothing.
    let mut frame = frame();
    let size = [768, 768];
    let mut raster = Raster::new(&frame, size, false);
    let (corner, far) = (SHAPE.corner(), SHAPE.far());
    let middle = Vec3::new((corner[0] + far[0]) / 2.0, 20.0, (corner[1] + far[1]) / 2.0);
    let mut levels = BTreeSet::new();
    let mut covered = 0u64;
    for eye in eyes() {
        let uploads = frame.prepare(eye, None);
        levels.extend(borders(&frame));
        for (turn, slant) in [(0.3f32, 0.6f32), (1.9, 0.9), (3.4, 0.45), (4.8, 1.2)] {
            let toward = Vec3::new(turn.cos() * slant.cos(), -slant.sin(), turn.sin() * slant.cos());
            let view = look_to_mat4(middle - toward * 400.0, toward, Vec3::Y);
            let projection = directx::orthographic(-100.0, 100.0, -100.0, 100.0, 800.0, 1.0);
            let pixels = raster.draw(&frame, &uploads, projection * view);
            let at = |x: u32, y: u32| pixels[(y * size[0] + x) as usize][1] > 0.5;
            for x in 0..size[0] {
                let column: Vec<u32> = (0..size[1]).filter(|&y| at(x, y)).collect();
                covered += column.len() as u64;
                if let (Some(&top), Some(&bottom)) = (column.first(), column.last()) {
                    let gaps = (bottom - top + 1) as usize - column.len();
                    assert_eq!(gaps, 0, "a gap in column {x} for an eye at {eye:?} along {toward:?}");
                }
            }
        }
    }
    assert!(covered > 1_000_000, "{covered} pixels");
    let top = SETTINGS.levels as u8 - 1;
    assert_eq!(levels, (0..top).collect(), "a border between every pair of neighbouring levels");
}

#[test]
#[ignore = "needs a GPU"]
fn every_vertex_stands_at_the_models_height_within_the_decodes_precision() {
    // From straight above, a pixel a sample, each vertex standing on a sample (unmorphed, or morphed whole) drawn
    // as a point with its own height, which the rasteriser's interpolation can't blur: the pixel there holds
    // the height the vertex stage computed, which the model's height must be within the decode's precision of.
    let mut frame = frame();
    let samples = SHAPE.samples();
    let mut raster = Raster::new(&frame, samples, true);
    let (corner, far) = (SHAPE.corner(), SHAPE.far());
    // Pixel (i, j)'s centre is sample (i, j): the left edge half a sample before the corner, and +Z down.
    let half = SHAPE.spacing / 2.0;
    let view = look_to_mat4(Vec3::new(0.0, 200.0, 0.0), Vec3::NEG_Y, Vec3::NEG_Z);
    let projection = directx::orthographic(
        corner[0] - half,
        far[0] + half,
        -(far[1] + half),
        -(corner[1] - half),
        400.0,
        1.0,
    );
    let bound = 4.0 * f32::EPSILON * f32::max(SHAPE.height_min.abs(), SHAPE.height_max.abs());
    let (mut checked, mut missed) = (0, 0);
    for eye in eyes() {
        let uploads = frame.prepare(eye, None);
        let pixels = raster.draw(&frame, &uploads, projection * view);
        let tree = frame.tree();
        let height = |sample: [u32; 2]| tree.metres(raw(sample));
        let mut standing: HashMap<[u32; 2], f32> = HashMap::new();
        for (patch, grid) in corners(tree, frame.selection()) {
            for corner in grid {
                let [x, y, z] = tree.vertex(&patch, corner, [eye[0], eye[2]], height);
                let sample = [x - SHAPE.corner()[0], z - SHAPE.corner()[1]];
                if sample.iter().all(|value| value.fract() == 0.0) {
                    standing.insert(sample.map(|value| value as u32), y);
                }
            }
        }
        for (sample, model) in standing {
            let [drawn, covered] = pixels[(sample[1] * samples[0] + sample[0]) as usize];
            // A vertex whose morph ends a rounding short of whole on one side and whole on the other stands on
            // the sample on only one: the GPU's then draws no point there.
            if covered < 0.5 {
                missed += 1;
                continue;
            }
            assert!((drawn - model).abs() <= bound, "sample {sample:?}: drawn {drawn}, the model's {model}");
            checked += 1;
        }
    }
    assert!(checked > 20_000, "{checked} vertices");
    assert!(missed * 100 <= checked, "{missed} of {checked} samples had no vertex on the GPU");
}

#[test]
fn a_cascade_casts_no_finer_than_its_texels_tell_apart() {
    let frame = frame();
    // The test terrain's squares are 1 m at level 0, twice as wide a level up, and it has four levels.
    let finest: Vec<u32> = [0.25, 1.0, 1.5, 2.0, 3.9, 4.0, 100.0].map(|texel| frame.finest_for(texel)).into();
    assert_eq!(finest, [0, 0, 1, 1, 2, 2, 3]);
}

#[test]
fn a_cascade_casts_its_own_patches_after_the_main_views_from_the_same_eye() {
    let mut frame = frame();
    let eye = [0.0, 20.0, 0.0];
    frame.prepare(eye, None);
    let main = frame.instances().len() as u32;
    let main_patches = frame.stats().patches;
    // A cascade over the whole terrain from above, and one that sees none of it.
    let cascade = |middle: Vec3| {
        let view = look_to_mat4(middle + Vec3::Y * 400.0, Vec3::NEG_Y, Vec3::NEG_Z);
        let projection = directx::orthographic(-200.0, 200.0, -200.0, 200.0, 800.0, 1.0);
        sapphire_math::Frustum::from_view_proj(&(projection * view))
    };
    let (near, far) = (cascade(Vec3::ZERO), cascade(Vec3::new(5000.0, 0.0, 0.0)));
    frame.prepare_casts(&[(0, near, 0), (1, near, 2), (2, far, 0)]);
    assert_eq!(frame.stats().patches, main_patches, "the main view's counts stand");
    assert_eq!(frame.cast_range(0).map(|range| range.start), Some(main), "after the main view's");
    let (fine, coarse) = (frame.cast_range(0).expect("cast"), frame.cast_range(1).expect("cast"));
    assert_eq!(fine.end, coarse.start);
    assert_eq!(coarse.end, frame.instances().len() as u32);
    assert!(frame.cast_range(2).is_none(), "a cascade that sees none of it casts nothing");
    let levels =
        |range: Range<u32>| frame.instances()[range.start as usize..range.end as usize].iter().map(|q| q[2]);
    assert!(levels(coarse.clone()).all(|level| level >= 2), "no finer than it asked");
    assert!(levels(fine.clone()).any(|level| level < 2), "the near cascade's own finest");
    assert!(coarse.len() < fine.len());
    let quarters = (fine.len() + coarse.len()) as u32;
    assert!(frame.stats().cast_patches > 0 && frame.stats().cast_patches <= quarters);
    // The next frame starts again: no cascade is kept from the last.
    frame.prepare(eye, None);
    assert!(frame.cast_range(0).is_none() && frame.instances().len() as u32 == main);
}
