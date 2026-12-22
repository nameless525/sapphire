//! The shelter's filter on the GPU (M6 V5d): `frame.wgsl`'s own `shelter_open`, gathered and loaded, over maps
//! of its own, with no renderer, and the CPU's model of it. Run with
//! `cargo test -p sapphire_render --lib precipitation::gpu_tests -- --ignored`.

use super::*;

/// The shelter's filtered read in one gather (M6 V5d, [`ShelterRead::Gather`]) is its four loads' to the bit on the
/// GPU: `frame.wgsl`'s own `shelter_open`, built with `SHELTER_GATHER` on and off and bound as the renderer binds
/// it (a non-filtering nearest sampler at the frame group's binding 10), over maps of a single texel, of odd sizes
/// and of the stage's three tiles a side, near the origin and far from it, at random points across each and a few
/// texels past every edge, on the texels' centres and corners along the edges, and far off the map; and both within
/// a hair of the CPU's filter of the same four texels.
#[test]
#[ignore = "needs a GPU"]
fn the_shelters_gather_reads_its_four_loads_bit_for_bit() {
    use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
    use wgpu::ShaderStages as S;

    let frame = shaders::ShaderFile::Frame.compiled_in();
    let start = frame.find("const SHELTER_ZERO: f32").expect("the shelter's constants");
    let end =
        frame.find("// Whether `position` is under the open sky").expect("the exposure, past the filter");
    let source = format!(
        "@group(0) @binding(0) var shelter_map: texture_2d<u32>;\n\
         @group(0) @binding(1) var<uniform> place: vec4<f32>;\n\
         @group(0) @binding(2) var<storage, read> probes: array<vec4<f32>>;\n\
         @group(0) @binding(3) var<storage, read_write> opens: array<f32>;\n\
         @group(0) @binding(10) var character_sampler: sampler;\n{}\n\
         @compute @workgroup_size(64)\n\
         fn cs_shelter(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
             if id.x < arrayLength(&probes) {{\n\
                 opens[id.x] = shelter_open(shelter_map, place, probes[id.x].xyz);\n\
             }}\n\
         }}\n",
        &frame[start..end]
    );
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let device = gpu.device();
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let buffer_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: S::COMPUTE,
        ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
        count: None,
    };
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: S::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            buffer_entry(1, wgpu::BufferBindingType::Uniform),
            buffer_entry(2, wgpu::BufferBindingType::Storage { read_only: true }),
            buffer_entry(3, wgpu::BufferBindingType::Storage { read_only: false }),
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                visibility: S::COMPUTE,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let [gather, loads] = [1.0, 0.0].map(|on| {
        device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("cs_shelter"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &[(GATHER_CONSTANT, on)],
                ..Default::default()
            },
            cache: None,
        })
    });
    // The character prepass's sampler, which the world's frame group binds there: nearest, clamped to the edge.
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
    let mut next = {
        let mut state = 0x9E37_79B9_u32;
        move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32
        }
    };
    // (size, texels a meter, origin): one texel, odd sizes, the desktop and mobile cooks' three tiles a side.
    let maps = [
        (1, 1.0, [2.0, -3.0]),
        (37, 2.0, [-9.3, 4.1]),
        (192, 1.0, [-96.5, 1000.25]),
        (384, 2.0, [-96.0, -96.0]),
        (384, 2.0, [5123.5, -7781.0]),
    ];
    let (mut shut, mut open, mut between) = (0, 0, 0);
    for (size, texels_per_meter, origin) in maps {
        let heights = (0..size * size)
            .map(|_| if next() < 0.3 { SHELTER_OPEN } else { encode_height(-2.0 + 12.0 * next()) })
            .collect();
        let map = ShelterMap { origin, texels_per_meter, size, heights };
        assert!(map.is_valid());
        let at = |texel: f32, axis: usize| origin[axis] + texel / texels_per_meter;
        let reach = size as f32 + 6.0;
        let mut probes: Vec<[f32; 4]> = (0..6000)
            .map(|_| [at(-3.0 + reach * next(), 0), -3.0 + 14.0 * next(), at(-3.0 + reach * next(), 1), 0.0])
            .collect();
        // The texels' centres and corners along every edge, each at a height under and over its occluders.
        let size = size as f32;
        let edges = [-2.0, -1.0, 0.0, 1.0, size - 2.0, size - 1.0, size, size + 1.0];
        for x in edges.iter().flat_map(|&x| [x, x + 0.5]) {
            for z in edges.iter().flat_map(|&z| [z, z + 0.5]) {
                for y in [-2.5, 4.0, 11.0] {
                    probes.push([at(x, 0), y, at(z, 1), 0.0]);
                }
            }
        }
        for far in [-1.0e4, 1.0e4] {
            probes.extend([[far, 0.0, origin[1], 0.0], [origin[0], 0.0, far, 0.0], [far, 0.0, far, 0.0]]);
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: map.size, height: map.size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        upload(gpu.queue(), &texture, map.size, &map.heights);
        let view = texture.create_view(&Default::default());
        let buffer = |bytes: &[u8], usage: wgpu::BufferUsages| {
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes.len() as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue().write_buffer(&buffer, 0, bytes);
            buffer
        };
        let place = [origin[0], origin[1], texels_per_meter, size];
        let place = buffer(bytemuck::bytes_of(&place), wgpu::BufferUsages::UNIFORM);
        let inputs = buffer(bytemuck::cast_slice(&probes), wgpu::BufferUsages::STORAGE);
        let bytes = (probes.len() * size_of::<f32>()) as u64;
        let read = |pipeline: &wgpu::ComputePipeline| -> Vec<f32> {
            let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;
            let results = buffer(&vec![0; bytes as usize], usage);
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: bytes,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: place.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 2, resource: inputs.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 3, resource: results.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 10, resource: wgpu::BindingResource::Sampler(&sampler) },
                ],
            });
            let mut encoder = device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &group, &[]);
                pass.dispatch_workgroups(probes.len().div_ceil(64) as u32, 1, 1);
            }
            encoder.copy_buffer_to_buffer(&results, 0, &readback, 0, bytes);
            gpu.queue().submit([encoder.finish()]);
            readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
            device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
            bytemuck::pod_collect_to_vec(&readback.get_mapped_range(..).expect("mapped"))
        };
        let (gathered, loaded) = (read(&gather), read(&loads));
        for ((probe, gathered), loaded) in probes.iter().zip(&gathered).zip(&loaded) {
            assert_eq!(gathered.to_bits(), loaded.to_bits(), "{size} texels, at {probe:?}");
            let cpu = cpu_open(&map, *probe);
            assert!(
                (gathered - cpu).abs() <= 1.0e-3,
                "{size} texels, at {probe:?}: {gathered} on the CPU {cpu}"
            );
            match *gathered {
                0.0 => shut += 1,
                1.0 => open += 1,
                _ => between += 1,
            }
        }
    }
    assert!(shut > 1000 && open > 1000 && between > 1000, "{shut} shut, {open} open, {between} between");
}

/// The CPU's `shelter_open`: the four texels about `probe` filtered as the shader filters them.
fn cpu_open(map: &ShelterMap, probe: [f32; 4]) -> f32 {
    let texel = [0, 1].map(|axis| (probe[2 * axis] - map.origin[axis]) * map.texels_per_meter - 0.5);
    let low = texel.map(f32::floor);
    let open = |dx: f32, dz: f32| {
        let (x, z, size) = (low[0] + dx, low[1] + dz, map.size as f32);
        let on = (0.0..size).contains(&x) && (0.0..size).contains(&z);
        let height = on.then(|| decode_height(map.heights[z as usize * map.size as usize + x as usize]));
        if height.flatten().is_some_and(|height| probe[1] < height) { 0.0 } else { 1.0 }
    };
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let t = [texel[0] - low[0], texel[1] - low[1]];
    mix(mix(open(0.0, 0.0), open(1.0, 0.0), t[0]), mix(open(0.0, 1.0), open(1.0, 1.0), t[0]), t[1])
}
