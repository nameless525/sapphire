//! Full buffers (review RA-004): instances, draw records and per-object light lists past their
//! buffers' limits are left out, counted, and the frame draws everything else as it would.
//! The limits are made small for the tests (`Renderer::limit_buffers`). And a patched draw list (M6 J6b) draws
//! what a rebuilt one does, frame by frame. They need a GPU: run
//! them with `cargo test -p sapphire_render --lib -- --ignored`, in debug and release builds.

use glam::{Mat4, Vec3};
use sapphire_assets::material::{AlphaMode, DistanceStylization, EnvironmentMaterial, Material, Terminator};
use sapphire_assets::mesh::{
    MaterialSlot, Mesh, PositionFormat, Submesh, VERTEX_COLOR_NEUTRAL, Vertex, VertexFlags,
};
use sapphire_assets::texture::Swizzle;
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc, wgpu};

use crate::graph::{FrameGraph, GraphExecutor};
use crate::{
    AmbientLight, BloomParams, CameraData, ColorGrade, DirectionalLight, FramePacketRing, InstanceId,
    LightKind, LightPath, LocalLight, MeshHandle, MeshInstance, PostParams, RenderSettings, RenderStats,
    Renderer, SkyGradient, ToneCurve, ViewData, Vignette,
};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Image side in pixels.
const SIDE: u32 = 64;
/// Quads per row of the grid the instances stand in.
const COLUMNS: u32 = 4;

fn gpu() -> GpuContext {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device")
}

/// Post-processing that shows linear values below about 0.98 as they are.
fn passthrough() -> PostParams {
    PostParams {
        exposure: 0.0,
        bloom: BloomParams { intensity: 0.0, ..BloomParams::default() },
        tone_curve: ToneCurve {
            linear_start: 0.001,
            linear_length: 0.99,
            black_tightness: 1.0,
            ..ToneCurve::default()
        },
        grade_a: ColorGrade::NEUTRAL,
        grade_b: ColorGrade::NEUTRAL,
        grade_blend: 0.0,
        filter_strength: 1.0,
        vignette: Vignette { intensity: 0.0, ..Vignette::default() },
        ..PostParams::default()
    }
}

/// A lit environment material of `color` that glows a little, so every quad shows whatever
/// lights it.
fn environment(color: Vec3) -> Material {
    let material = EnvironmentMaterial {
        base_color: color.extend(1.0).to_array(),
        alpha: AlphaMode::Opaque,
        specular_clamp: 0.0,
        terminator: Terminator { width: 0.0, growth: 0.0, band: None },
        distance: DistanceStylization { start: 0.0, end: 0.0, desaturation: 0.0 },
        emission: (color * 0.2).to_array(),
        ..EnvironmentMaterial::default()
    };
    let swizzles = [Swizzle::IDENTITY; EnvironmentMaterial::TEXTURE_SLOTS.len()];
    Material::from_document(&material, &swizzles).expect("a valid material")
}

/// A 0.2 m square facing +z at the origin, its two triangles one submesh each when `split`, in
/// two colors.
fn quad(split: bool, right: f32) -> Mesh {
    let corner = |x: f32, y: f32| Vertex {
        position: [x * 0.1, y * 0.1, 0.0],
        normal: [0.0, 0.0, 1.0],
        outline_normal: [0.0, 0.0, 1.0],
        uv: [x, y],
        color: VERTEX_COLOR_NEUTRAL,
        flags: VertexFlags::NONE,
    };
    let vertices = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(right, 1.0), corner(-1.0, 1.0)];
    let submeshes = if split {
        vec![
            Submesh { first_index: 0, index_count: 3, material: 0 },
            Submesh { first_index: 3, index_count: 3, material: 1 },
        ]
    } else {
        vec![Submesh { first_index: 0, index_count: 6, material: 0 }]
    };
    let slots = vec![
        MaterialSlot::embedded("warm", environment(Vec3::new(0.8, 0.5, 0.2))),
        MaterialSlot::embedded("cool", environment(Vec3::new(0.2, 0.5, 0.8))),
    ];
    Mesh::from_vertices(&vertices, vec![0, 1, 2, 0, 2, 3], submeshes, slots, PositionFormat::Unorm16)
}

/// The instances: `count` quads in a grid, in slot order.
fn instances(mesh: MeshHandle, count: u32) -> Vec<MeshInstance> {
    (0..count)
        .map(|index| {
            let (column, row) = (index % COLUMNS, index / COLUMNS);
            let position = Vec3::new(column as f32 * 0.25 - 0.375, row as f32 * 0.25 - 0.375, 0.0);
            MeshInstance {
                id: InstanceId(u64::from(index)),
                mesh,
                transform: Mat4::from_translation(position),
            }
        })
        .collect()
}

/// Buffer limits for a scene: instances, draw records and per-object light lists.
#[derive(Clone, Copy, Debug)]
struct Limits {
    instances: u64,
    draws: u64,
    light_lists: u64,
}

/// A frame of `count` quads (split into two submeshes each where `split`) under `limits`,
/// lit by a point light on the per-object path: its pixels and the renderer's stats. Fails on
/// any validation error.
fn render(gpu: &GpuContext, count: u32, split: bool, limits: Option<Limits>) -> (Vec<u8>, RenderStats) {
    let settings =
        RenderSettings { light_path: LightPath::PerObject, max_lights: 8, ..RenderSettings::default() };
    let mut renderer = Renderer::new(gpu, FORMAT, settings).expect("renderer");
    if let Some(limits) = limits {
        renderer.limit_buffers(limits.instances, limits.draws, Some(limits.light_lists), None);
    }
    let mesh = upload(&mut renderer, split);
    let target = target(gpu);
    let view = target.create_view(&Default::default());
    let mut executor = GraphExecutor::new();
    let mut packets = FramePacketRing::new();
    // Two frames: the second draws what the first uploaded and chose, as every later one would.
    draw(gpu, (&mut renderer, &mut executor, &mut packets), &view, instances(mesh, count), &[]);
    draw(gpu, (&mut renderer, &mut executor, &mut packets), &view, Vec::new(), &[]);
    (read(gpu, &target), renderer.stats())
}

/// The quad (`split` or not), uploaded to `renderer`.
fn upload(renderer: &mut Renderer, split: bool) -> MeshHandle {
    upload_quad(renderer, quad(split, 1.0))
}

fn upload_quad(renderer: &mut Renderer, mesh: Mesh) -> MeshHandle {
    let mesh = mesh.to_cooked().expect("cook");
    let mesh = Mesh::read(&mesh).expect("a valid mesh");
    let materials = renderer.upload_embedded_materials(mesh).expect("materials");
    renderer.upload_mesh(mesh, &materials).expect("upload")
}

/// A target to draw into and read back.
fn target(gpu: &GpuContext) -> wgpu::Texture {
    gpu.device().create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}

/// One frame into `view`, lit by a point light on the per-object path, adding or changing `changed` and removing
/// `removed`. Fails on any validation error.
fn draw(
    gpu: &GpuContext,
    (renderer, executor, packets): (&mut Renderer, &mut GraphExecutor, &mut FramePacketRing),
    view: &wgpu::TextureView,
    mut changed: Vec<MeshInstance>,
    removed: &[u64],
) {
    let packet = packets.begin();
    packet.views.push(ViewData::new(CameraData::look_at(
        Vec3::new(0.0, 0.0, 1.5),
        Vec3::ZERO,
        Vec3::Y,
        0.8,
        1.0,
        0.05,
    )));
    packet.sun = DirectionalLight { direction: Vec3::NEG_Z, color: Vec3::ONE, intensity: 0.5 };
    packet.lights.push(LocalLight {
        position: Vec3::new(0.2, 0.1, 0.3),
        color: Vec3::ONE,
        intensity: 0.5,
        range: 1.0,
        kind: LightKind::Point,
    });
    let sky = Vec3::new(0.05, 0.05, 0.1);
    packet.sky = SkyGradient { zenith: sky, horizon: sky, ground: sky };
    packet.ambient = AmbientLight { sky: Vec3::ZERO, ground: Vec3::ZERO, intensity: 0.0 };
    packet.shadow_tint = Vec3::ONE;
    packet.post = passthrough();
    packet.instances.changed.append(&mut changed);
    packet.instances.removed.extend(removed.iter().copied().map(InstanceId));
    let scope = gpu.device().push_error_scope(wgpu::ErrorFilter::Validation);
    renderer.prepare(gpu, packets.current());
    let mut graph = FrameGraph::new();
    let output = graph.import_texture("target", view);
    renderer.record(&mut graph, output).expect("a view and a target");
    executor.execute(gpu, graph).expect("a valid graph");
    let error = pollster::block_on(scope.pop());
    assert!(error.is_none(), "{error:?}");
}

/// `texture`'s texels, row by row.
fn read(gpu: &GpuContext, texture: &wgpu::Texture) -> Vec<u8> {
    let padded = (SIDE * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device().create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded * SIDE),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device().create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(SIDE),
            },
        },
        texture.size(),
    );
    gpu.queue().submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
    gpu.device().poll(wgpu::PollType::wait_indefinitely()).expect("poll");
    let mapped = buffer.get_mapped_range(..).expect("mapped");
    mapped.chunks(padded as usize).flat_map(|row| &row[..(SIDE * 4) as usize]).copied().collect()
}

#[test]
#[ignore = "needs a GPU"]
fn first_instance_and_record_offsets_draw_the_same_mixed_runs() {
    let gpu = gpu();
    if !gpu.caps().base_vertex_first_instance {
        return;
    }
    let render = |offsets| {
        let settings = RenderSettings { draw_runs: crate::DrawRuns::EveryViewOpaque, ..Default::default() };
        let mut renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        if offsets {
            renderer.use_record_offsets();
        }
        // The group draws two runs of A's triangles, B alone, two runs of C's triangles, then D
        // alone. Both buffers are revisited and the instances of a run have nonadjacent records.
        // Move one corner so a wrong base vertex shows up for both runs and lone draws,
        // even though all four meshes have identical quantization bounds.
        let [a, b, c, d] = [(true, 1.0), (false, 0.5), (true, 0.0), (false, -0.5)]
            .map(|(split, right)| upload_quad(&mut renderer, quad(split, right)));
        let mut grid = instances(a, 6);
        grid[1].mesh = b;
        grid[2].mesh = c;
        grid[4].mesh = c;
        grid[5].mesh = d;
        let target = target(&gpu);
        let view = target.create_view(&Default::default());
        let mut executor = GraphExecutor::new();
        let mut packets = FramePacketRing::new();
        draw(&gpu, (&mut renderer, &mut executor, &mut packets), &view, grid, &[]);
        let stats = renderer.stats();
        let main = stats.passes.main;
        assert_eq!(main.instances - main.draws, 4, "four pairs of draws");
        (read(&gpu, &target), (stats.passes, stats.runs, stats.state_changes))
    };
    let (pixels, counts) = render(false);
    let (reference, expected) = render(true);
    let (passes, runs, changes) = counts;
    let (expected_passes, expected_runs, offsets) = expected;
    assert_eq!((passes, runs), (expected_passes, expected_runs));
    assert_eq!(changes.materials, offsets.materials);
    assert_eq!(changes.pipelines, offsets.pipelines);
    assert!(changes.vertex_buffers < offsets.vertex_buffers);
    assert!(pixels == reference, "the direct draw selected different vertices or records");
}

#[test]
#[ignore = "needs a GPU"]
fn instances_past_the_instance_buffers_limit_dont_draw() {
    let gpu = gpu();
    // Each scene's instances fill the lists' limit too, as on any device: a list is 16 times
    // smaller than an instance.
    let limits = |slots| Limits { instances: slots, draws: 1024, light_lists: slots };
    for (count, limit) in [(7, 8), (8, 8), (9, 8), (12, 8)] {
        let (pixels, stats) = render(&gpu, count, false, Some(limits(u64::from(limit))));
        let over = count.saturating_sub(limit);
        assert_eq!(
            (stats.instances, stats.instances_over_limit, stats.lights.lists_over_limit),
            (count, over, over),
            "{count} instances, room for {limit}"
        );
        assert_eq!(stats.draws, count.min(limit));
        // The instances that fit draw exactly as they would alone, and the rest would show.
        let (alone, _) = render(&gpu, count.min(limit), false, None);
        assert!(pixels == alone, "{count} instances, room for {limit}: the first {limit} differ");
        if over > 0 {
            assert!(render(&gpu, count, false, None).0 != alone, "the instances left out are in view");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn instances_whose_draws_pass_the_records_limit_dont_draw() {
    let gpu = gpu();
    // Two draws an instance: five records hold two whole instances, not the third's first draw.
    for (count, records, drawn) in [(2, 5, 2), (3, 5, 2), (3, 6, 3), (4, 6, 3)] {
        let limits = Limits { instances: 64, draws: records, light_lists: 64 };
        let (pixels, stats) = render(&gpu, count, true, Some(limits));
        assert_eq!(
            (stats.draws, stats.draws_over_limit),
            (2 * drawn, 2 * (count - drawn)),
            "{count} instances, room for {records} draws"
        );
        let (alone, _) = render(&gpu, drawn, true, None);
        assert!(pixels == alone, "{count} instances, room for {records} draws: the first {drawn} differ");
        if drawn < count {
            assert!(render(&gpu, count, true, None).0 != alone, "the instances left out are in view");
        }
    }
}

/// The kept draw list (M6 J6b) draws what a rebuilt one does: two renderers, one patching its list and one
/// rebuilding it for every change, take the same packets (instances leaving, coming into freed slots with another
/// mesh, changing mesh, so the records after them move up or down or stay), and every frame's pixels match, though
/// the patching one wrote only the records that changed.
#[test]
#[ignore = "needs a GPU"]
fn a_patched_draw_list_draws_what_a_rebuilt_one_does() {
    let gpu = gpu();
    let renderer = |patch_draw_list| {
        let settings = RenderSettings {
            light_path: LightPath::PerObject,
            max_lights: 8,
            patch_draw_list,
            ..RenderSettings::default()
        };
        let mut renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
        // Two triangles in two colours a quad, then one: a record moved shows as the wrong quad.
        let meshes = [upload(&mut renderer, true), upload(&mut renderer, false)];
        (renderer, GraphExecutor::new(), FramePacketRing::new(), target(&gpu), meshes)
    };
    let (mut patching, mut rebuilding) = (renderer(true), renderer(false));
    // The same changes, by each renderer's own handles for the same two meshes.
    let frames = |[split, whole]: [MeshHandle; 2]| -> [(Vec<MeshInstance>, &[u64]); 7] {
        let at = |id: u64, mesh, place: u32| {
            let instance = instances(mesh, place + 1)[place as usize];
            MeshInstance { id: InstanceId(id), ..instance }
        };
        [
            (instances(split, 16), &[]),
            (Vec::new(), &[5]),
            (vec![at(100, whole, 5)], &[]),
            (vec![at(2, whole, 2)], &[]),
            (vec![at(101, split, 14)], &[14]),
            (vec![at(9, whole, 9)], &[3]),
            (Vec::new(), &[]),
        ]
    };
    let plans = [frames(patching.4), frames(rebuilding.4)];
    for frame in 0..plans[0].len() {
        let mut pixels = Vec::new();
        for ((renderer, executor, packets, target, _), plan) in
            [&mut patching, &mut rebuilding].into_iter().zip(&plans)
        {
            let view = target.create_view(&Default::default());
            let (changed, removed) = &plan[frame];
            draw(&gpu, (renderer, executor, packets), &view, changed.clone(), removed);
            pixels.push(read(&gpu, target));
        }
        assert!(pixels[0] == pixels[1], "frame {frame}: the patched list draws otherwise");
        let (patched, rebuilt) = (patching.0.stats(), rebuilding.0.stats());
        assert_eq!(
            patched.draw_list_builds, rebuilt.draw_list_builds,
            "frame {frame}: built on the same frames"
        );
        // The first frame lists every record, and the last changes nothing; the rest patch.
        let patches = (frame as u32).clamp(0, 5);
        assert_eq!((patched.draw_list_patches, rebuilt.draw_list_patches), (patches, 0), "frame {frame}");
        if (1..6).contains(&frame) {
            assert!(
                patched.draw_records_written < rebuilt.draw_records_written,
                "frame {frame}: sent the changes"
            );
        }
    }
}

/// A recorded frame whose graph never ran sent no run records. The next frame has to send
/// them, and a later one can keep them even when its instances move.
#[test]
#[ignore = "needs a GPU"]
fn only_an_executed_graph_leaves_run_records_to_keep() {
    let gpu = gpu();
    let settings = RenderSettings { draw_runs: crate::DrawRuns::EveryViewOpaque, ..Default::default() };
    let mut renderer = Renderer::new(&gpu, FORMAT, settings).expect("renderer");
    let mesh = upload(&mut renderer, true);
    let mut grid = instances(mesh, 6);
    let target = target(&gpu);
    let view = target.create_view(&Default::default());
    let mut executor = GraphExecutor::new();
    let mut packets = FramePacketRing::new();
    let packet = packets.begin();
    packet.views.push(ViewData::new(CameraData::look_at(
        Vec3::new(0.0, 0.0, 1.5),
        Vec3::ZERO,
        Vec3::Y,
        0.8,
        1.0,
        0.05,
    )));
    packet.instances.changed.clone_from(&grid);
    renderer.prepare(&gpu, packets.current());
    {
        let mut graph = FrameGraph::new();
        let output = graph.import_texture("target", &view);
        renderer.record(&mut graph, output).expect("a view and a target");
    }
    let bytes = renderer.stats().runs.record_bytes;
    assert!(bytes > 0);
    draw(&gpu, (&mut renderer, &mut executor, &mut packets), &view, Vec::new(), &[]);
    let first = read(&gpu, &target);
    assert_eq!(renderer.stats().runs.record_bytes, bytes);
    draw(&gpu, (&mut renderer, &mut executor, &mut packets), &view, Vec::new(), &[]);
    assert_eq!(renderer.stats().runs.record_bytes, 0);
    assert!(read(&gpu, &target) == first);
    grid[0].transform = Mat4::from_translation(Vec3::new(0.3, 0.3, 0.0));
    draw(&gpu, (&mut renderer, &mut executor, &mut packets), &view, vec![grid[0]], &[]);
    assert_eq!(renderer.stats().runs.record_bytes, 0);
    assert!(read(&gpu, &target) != first);
    draw(&gpu, (&mut renderer, &mut executor, &mut packets), &view, Vec::new(), &[0]);
    let sent = renderer.stats().runs.record_bytes;
    assert!(sent > 0 && sent < bytes);
}

/// An inset can extend the world's runs past the end of the current buffer. A replacement
/// needs the whole prefix even when the previous frame's inset only needed the suffix.
#[test]
#[ignore = "needs a GPU"]
fn extending_a_run_buffer_keeps_the_right_prefix_even_when_it_grows() {
    use crate::{draw::RunRecords, gpu_types::DrawData};
    let gpu = gpu();
    let (device, queue) = (gpu.device(), gpu.queue());
    let mut records = RunRecords::new(device);
    let mut belt = wgpu::util::StagingBelt::new(device.clone(), 4096);
    let draws: Vec<_> = (1..=2048)
        .map(|instance| DrawData { instance, material: 0, dequantize: Default::default() })
        .collect();
    for (len, kept, written) in [(5, 0, 5), (7, 5, 2), (2048, 5, 2048)] {
        assert_eq!(records.reserve(device, queue, len, kept), written);
        let mut encoder = device.create_command_encoder(&Default::default());
        let indices: Vec<_> = (0..len as u32).collect();
        records.write(&mut belt, &mut encoder, &indices, &draws);
        belt.finish();
        queue.submit([encoder.finish()]);
        belt.recall();
        let expected: &[u8] = bytemuck::cast_slice(&draws[..len]);
        let slice = records.buffer().slice(..expected.len() as u64);
        let (tx, rx) = std::sync::mpsc::channel();
        wgpu::util::DownloadBuffer::read_buffer(device, queue, &slice, move |data| {
            tx.send(data.expect("read run records").to_vec()).expect("receiver");
        });
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        assert!(rx.try_recv().expect("readback") == expected, "{len} records");
    }
}
