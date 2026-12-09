//! GPU tests of what [`GpuCaps`](super::GpuCaps) reports. Run with `cargo test -p sapphire_rhi -- --ignored`.

use wgpu::{TextureFormat, TextureUsages};

use crate::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};

/// The reflection probes' storage (M5 L0): one 2D texture of `6 × n` `Rgba16Float` layers,
/// written by a compute shader through a 2D array storage view as the prefilter writes, holds
/// cube `i`'s faces at layers `6i..6i + 6` in wgpu's face order. It reads the same as a 2D
/// array of faces, the face picked by hand, on every device, and as a cube array where the
/// device has them. CPU adapters (lavapipe, WARP) must have them. Without them (the iOS
/// Simulator) wgpu must refuse a module that declares a cube array, which is what keeps the
/// cube array lookup off that device. Run with `cargo test -p sapphire_rhi -- --ignored`.
#[test]
#[ignore = "needs a GPU"]
fn probe_layers_read_as_faces_everywhere_and_as_cubes_where_the_device_has_them() {
    // A read's group: the view it reads, the sampler and what it saw.
    fn read_back<'a>(
        view: &'a wgpu::TextureView,
        sampler: &'a wgpu::Sampler,
        seen: &'a wgpu::Buffer,
    ) -> [wgpu::BindGroupEntry<'a>; 3] {
        [
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(sampler) },
            wgpu::BindGroupEntry { binding: 3, resource: seen.as_entire_binding() },
        ]
    }

    const CUBES: u32 = 3;
    const SIDE: u32 = 4;
    // The directions each cube is read at: every face's centre, and a point off it.
    const DIRECTIONS: &str = r"
fn direction(face: u32, off_centre: bool) -> vec3<f32> {
    let axes = array<vec3<f32>, 6>(
        vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(0.0, -1.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0),
    );
    let axis = axes[face];
    let off = 0.3 * vec3<f32>(axis.y + axis.z, axis.z + axis.x, axis.x + axis.y);
    return axis + select(vec3<f32>(0.0), off, off_centre);
}
";
    const FACES: &str = r"
@group(0) @binding(0) var written: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(1) var faces: texture_2d_array<f32>;
@group(0) @binding(2) var linear: sampler;
@group(0) @binding(3) var<storage, read_write> seen: array<vec4<f32>>;

// Every texel of layer `l` holds (l, 1 + l, 0.5, 1): exact in half floats.
@compute @workgroup_size(4, 4, 1)
fn cs_write(@builtin(global_invocation_id) id: vec3<u32>) {
    let layer = f32(id.z);
    textureStore(written, vec2<i32>(id.xy), i32(id.z), vec4<f32>(layer, 1.0 + layer, 0.5, 1.0));
}

// One thread per cube, face and point: the face picked from the direction by hand.
@compute @workgroup_size(6, 2, 1)
fn cs_faces(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = direction(id.x, id.y == 1u);
    let a = abs(d);
    var face: i32;
    var st: vec2<f32>;
    if a.x >= a.y && a.x >= a.z {
        face = select(1, 0, d.x > 0.0);
        st = select(vec2<f32>(d.z, -d.y), vec2<f32>(-d.z, -d.y), d.x > 0.0) / a.x;
    } else if a.y >= a.z {
        face = select(3, 2, d.y > 0.0);
        st = select(vec2<f32>(d.x, -d.z), vec2<f32>(d.x, d.z), d.y > 0.0) / a.y;
    } else {
        face = select(5, 4, d.z > 0.0);
        st = select(vec2<f32>(-d.x, -d.y), vec2<f32>(d.x, -d.y), d.z > 0.0) / a.z;
    }
    let layer = i32(id.z) * 6 + face;
    seen[(id.z * 6u + id.x) * 2u + id.y] = textureSampleLevel(faces, linear, st * 0.5 + 0.5, layer, 0.0);
}
";
    const CUBE_ARRAY: &str = r"
@group(0) @binding(1) var cubes: texture_cube_array<f32>;
@group(0) @binding(2) var linear: sampler;
@group(0) @binding(3) var<storage, read_write> seen: array<vec4<f32>>;

@compute @workgroup_size(6, 2, 1)
fn cs_cubes(@builtin(global_invocation_id) id: vec3<u32>) {
    let d = direction(id.x, id.y == 1u);
    seen[(id.z * 6u + id.x) * 2u + id.y] = textureSampleLevel(cubes, linear, d, i32(id.z), 0.0);
}
";

    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let desc = GpuContextDesc { hold_errors: true, ..GpuContextDesc::default() };
    let gpu = GpuContext::new(&instance, &desc, None).expect("device");
    let adapter = &gpu.caps().adapter;
    let on = format!("{} ({})", adapter.name, adapter.backend);
    let device = gpu.device();
    let module = |source: &str| {
        device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(format!("{DIRECTIONS}{source}").into()),
        })
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: SIDE, height: SIDE, depth_or_array_layers: 6 * CUBES },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::Rgba16Float,
        usage: TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = |dimension| {
        texture.create_view(&wgpu::TextureViewDescriptor { dimension: Some(dimension), ..Default::default() })
    };
    let faces = view(wgpu::TextureViewDimension::D2Array);
    let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let bytes = u64::from(12 * CUBES) * 16;
    let seen = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    // Runs `entry_point` of `module` over every cube, face and point (or every layer's texels
    // for `cs_write`) with `entries` as group 0.
    let dispatch = |module: &wgpu::ShaderModule, entry_point, entries: &[wgpu::BindGroupEntry<'_>]| {
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module,
            entry_point: Some(entry_point),
            compilation_options: Default::default(),
            cache: None,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            let layers = if entry_point == "cs_write" { 6 * CUBES } else { CUBES };
            pass.dispatch_workgroups(1, 1, layers);
        }
        gpu.queue().submit([encoder.finish()]);
    };
    // What the last read saw, checked against what was written.
    let check = |how: &str| {
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&seen, 0, &read, 0, bytes);
        gpu.queue().submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |mapped| mapped.expect("mapped"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let mapped = read.slice(..).get_mapped_range().expect("mapped");
        let values: Vec<f32> =
            mapped.as_chunks::<4>().0.iter().map(|word| f32::from_le_bytes(*word)).collect();
        assert_eq!(gpu.first_error(), None, "{how} on {on}");
        for (index, value) in values.as_chunks::<4>().0.iter().enumerate() {
            let (layer, point) = (index / 2, ["centre", "off centre"][index % 2]);
            let (cube, face) = (layer / 6, layer % 6);
            let layer = layer as f32;
            assert_eq!(
                *value,
                [layer, 1.0 + layer, 0.5, 1.0],
                "{how}: cube {cube} face {face}, {point}, on {on}"
            );
        }
    };

    let faces_module = module(FACES);
    dispatch(
        &faces_module,
        "cs_write",
        &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&faces) }],
    );
    dispatch(&faces_module, "cs_faces", &read_back(&faces, &sampler, &seen));
    check("read as faces");

    if gpu.caps().cube_array_textures {
        let cubes = view(wgpu::TextureViewDimension::CubeArray);
        dispatch(&module(CUBE_ARRAY), "cs_cubes", &read_back(&cubes, &sampler, &seen));
        check("read as cubes");
    } else {
        assert_ne!(
            adapter.device_type,
            wgpu::DeviceType::Cpu,
            "{on} is a CPU adapter, which must have cube arrays"
        );
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _ = module(CUBE_ARRAY);
        assert!(
            pollster::block_on(scope.pop()).is_some(),
            "{on} took a cube array shader without cube arrays"
        );
    }
}

/// MetalFX (M6 W17a): a device reports its scalers only where they run, and where the temporal one does, it is
/// made for the renderer's own formats and usages and encodes a frame through its own encoder, the textures
/// taken one guard at a time (a second guard on this thread would panic in a debug build). Anywhere else,
/// the iOS Simulator included, it reports none and making one answers `Unsupported`. Run with
/// `cargo test -p sapphire_rhi -- --ignored`.
#[test]
#[ignore = "needs a GPU"]
fn metal_fx_runs_where_the_device_reports_it_and_answers_unsupported_elsewhere() {
    use crate::metal_fx::{
        EXPOSURE_FORMAT, MetalFxError, ScalerTexture, TemporalScaler, TemporalScalerDesc, TemporalScalerFrame,
    };

    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let caps = gpu.caps();
    let on = format!("{} ({})", caps.adapter.name, caps.adapter.backend);
    eprintln!("MetalFX on {on}: {:?}", caps.metal_fx);
    if caps.adapter.backend != wgpu::Backend::Metal {
        assert_eq!(caps.metal_fx, Default::default(), "{on} isn't Metal");
    }
    let device = gpu.device();
    let sampled = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
    let texture = |format, usage| ScalerTexture { format, usage };
    let desc = TemporalScalerDesc {
        input_size: (96, 64),
        output_size: (144, 96),
        color: texture(TextureFormat::Rgba16Float, sampled),
        depth: texture(TextureFormat::Depth32FloatStencil8, sampled),
        motion: texture(TextureFormat::Rg16Float, sampled),
        reactive: texture(TextureFormat::R8Unorm, sampled),
        output: texture(
            TextureFormat::Rgba16Float,
            TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::STORAGE_BINDING,
        ),
    };
    let scaler = TemporalScaler::new(device, &desc);
    if !caps.metal_fx.temporal {
        assert_eq!(scaler.err(), Some(MetalFxError::Unsupported), "{on}");
        return;
    }
    let mut scaler = scaler.expect("a scaler where the device reports one");
    eprintln!("made in {:?}, {} bytes", scaler.cost().creation, scaler.cost().bytes);
    // The scene's depth either way it is kept (M6 F5): with the main pass's tie bit (above), or without.
    let plain_depth = TemporalScalerDesc { depth: texture(TextureFormat::Depth32Float, sampled), ..desc };
    let plain = TemporalScaler::new(device, &plain_depth).expect("a scaler on a plain 32-bit depth");
    eprintln!("another made in {:?}", plain.cost().creation);
    // A sampled-only output lacks the write MetalFX needs: refused at creation, never a GPU fault.
    let unwritable = TemporalScalerDesc { output: texture(TextureFormat::Rgba16Float, sampled), ..desc };
    assert!(
        matches!(
            TemporalScaler::new(device, &unwritable),
            Err(MetalFxError::Usage { texture: "output", .. })
        ),
        "{on}"
    );
    let make = |given: ScalerTexture, (width, height): (u32, u32)| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: given.format,
            usage: given.usage,
            view_formats: &[],
        })
    };
    let (input, output) = (desc.input_size, desc.output_size);
    let (color, depth, motion, reactive) = (
        make(desc.color, input),
        make(desc.depth, input),
        make(desc.motion, input),
        make(desc.reactive, input),
    );
    let exposure = make(texture(EXPOSURE_FORMAT, TextureUsages::TEXTURE_BINDING), (1, 1));
    let written = make(desc.output, output);
    let frame = TemporalScalerFrame {
        color: &color,
        depth: &depth,
        motion: &motion,
        reactive: &reactive,
        exposure: &exposure,
        output: &written,
        jitter: [0.25, -0.25],
        motion_scale: [-96.0, -64.0],
        reset: true,
    };
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut encoder = device.create_command_encoder(&Default::default());
    // A texture of another size is refused before anything is encoded.
    let wrong = TemporalScalerFrame { output: &color, ..frame };
    assert_eq!(scaler.encode(&mut encoder, &wrong), Err(MetalFxError::Mismatch { texture: "output" }));
    scaler.encode(&mut encoder, &frame).expect("encodes");
    gpu.queue().submit([encoder.finish()]);
    device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU finishes");
    assert!(pollster::block_on(scope.pop()).is_none(), "{on}");
}

/// MetalFX's spatial scaler (M6 W17b): where the device reports it, it is made as the renderer makes it, from post's
/// display-encoded frame in the target's sRGB format into a texture of the same format that the sharpen samples;
/// it refuses an output it can't render into, and upscales a flat frame to the same flat frame to within a code,
/// the sRGB textures read and written through plain views (Perceptual mode works on the encoded values). Anywhere
/// else making one answers `Unsupported`. Run with `cargo test -p sapphire_rhi -- --ignored`.
#[test]
#[ignore = "needs a GPU"]
fn metal_fx_spatial_upscales_a_display_frame_where_the_device_reports_it() {
    use crate::metal_fx::{MetalFxError, ScalerTexture, SpatialScaler, SpatialScalerDesc};

    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
    let caps = gpu.caps();
    let on = format!("{} ({})", caps.adapter.name, caps.adapter.backend);
    let device = gpu.device();
    let sampled = TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT;
    let texture = |format, usage| ScalerTexture { format, usage };
    let desc = SpatialScalerDesc {
        input_size: (96, 64),
        output_size: (192, 128),
        color: texture(TextureFormat::Rgba8UnormSrgb, sampled),
        output: texture(TextureFormat::Rgba8UnormSrgb, sampled | TextureUsages::COPY_SRC),
    };
    let scaler = SpatialScaler::new(device, &desc);
    if !caps.metal_fx.spatial {
        assert_eq!(scaler.err(), Some(MetalFxError::Unsupported), "{on}");
        return;
    }
    let mut scaler = scaler.expect("a scaler where the device reports one");
    eprintln!("MetalFX spatial on {on}: made in {:?}, {} bytes", scaler.cost().creation, scaler.cost().bytes);
    // MetalFX renders into its output (it asks for a render target and a shader read, no shader write): a sampled
    // output alone is refused at creation, never a GPU fault.
    let unrenderable = SpatialScalerDesc {
        output: texture(TextureFormat::Rgba8UnormSrgb, TextureUsages::TEXTURE_BINDING),
        ..desc
    };
    assert!(
        matches!(
            SpatialScaler::new(device, &unrenderable),
            Err(MetalFxError::Usage { texture: "output", .. })
        ),
        "{on}"
    );
    // A phone's swapchain's order, and the edge upscale's own format, are made too.
    for (color, output) in [
        (TextureFormat::Bgra8UnormSrgb, TextureFormat::Bgra8UnormSrgb),
        (TextureFormat::Rgba8UnormSrgb, TextureFormat::Rgb10a2Unorm),
    ] {
        let other =
            SpatialScalerDesc { color: texture(color, sampled), output: texture(output, sampled), ..desc };
        SpatialScaler::new(device, &other).unwrap_or_else(|error| panic!("{color:?} to {output:?}: {error}"));
    }
    let make = |given: ScalerTexture, (width, height): (u32, u32)| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: given.format,
            usage: given.usage,
            view_formats: &[],
        })
    };
    let color = make(desc.color, desc.input_size);
    let output = make(desc.output, desc.output_size);
    let (width, height) = desc.output_size;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(width * height * 4),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let mut encoder = device.create_command_encoder(&Default::default());
    assert_eq!(
        scaler.encode(&mut encoder, &output, &output),
        Err(MetalFxError::Mismatch { texture: "color" })
    );
    // Flat sRGB greys, dark to bright: each one's encoded value comes out, to within a code (Perceptual mode
    // isn't exact to the code on every level: an M5 Max moves some by one).
    let mut worst = 0.0_f64;
    for grey in [0.002_f64, 0.05, 0.2, 0.5, 0.8, 0.97] {
        let encoded = (255.0
            * if grey <= 0.003_130_8 { 12.92 * grey } else { 1.055 * grey.powf(1.0 / 2.4) - 0.055 })
        .round();
        for (texture, value) in [(&color, grey), (&output, 0.0)] {
            let view = texture.create_view(&Default::default());
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r: value, g: value, b: value, a: 1.0 }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        gpu.queue().submit([encoder.finish()]);
        // The scaler's own encoder, as the frame graph's raw-encoder pass gives it.
        let mut raw = device.create_command_encoder(&Default::default());
        scaler.encode(&mut raw, &color, &output).expect("encodes");
        gpu.queue().submit([raw.finish()]);
        encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            output.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 4),
                    rows_per_image: Some(height),
                },
            },
            output.size(),
        );
        gpu.queue().submit([std::mem::replace(
            &mut encoder,
            device.create_command_encoder(&Default::default()),
        )
        .finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("the GPU finishes");
        let off = {
            let bytes = buffer.get_mapped_range(..).expect("mapped");
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|pixel| (f64::from(pixel[0]) - encoded).abs())
                .fold(0.0, f64::max)
        };
        buffer.unmap();
        eprintln!("a flat {encoded} upscales {off} codes off at most");
        worst = worst.max(off);
    }
    assert!(pollster::block_on(scope.pop()).is_none(), "{on}");
    assert!(worst <= 1.0, "{on}: a flat frame came out {worst} codes off");
}
