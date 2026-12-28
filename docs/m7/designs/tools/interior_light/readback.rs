#![forbid(unsafe_code)]
// Optional test-only binary using the kit's locked metal/backend manifest.
// stdin: 64 256-byte views. stdout: 64² RGBA32F followed by two 64² RGBA16F captures.
use pollster::block_on;
use std::io::{self, Read, Write};
use std::time::Duration;
use wgpu::{self as w, BufferUsages as B, TextureFormat as T, TextureUsages as U, util::DeviceExt};

const VERTEX: &str = r#"
struct Vertex {
    @builtin(position) pos: vec4f,
    @location(3) @interpolate(flat) raw: u32,
}

@vertex
fn vs_quay(@builtin(instance_index) i: u32, @builtin(vertex_index) k: u32) -> Vertex {
    let quad = array(vec2f(0,0), vec2f(1,0), vec2f(0,1), vec2f(0,1), vec2f(1,0), vec2f(1,1));
    let x = i & 63u;
    let pixel = vec2f(f32(x), f32(i / 64u)) + quad[k];
    let pos = vec4f(pixel.x / 32.0 - 1.0, 1.0 - pixel.y / 32.0, 0.0, 1.0);
    return Vertex(pos, select(x, 0xffffffffu, x == 63u));
}
"#;
const TARGET: w::Extent3d = w::Extent3d {
    width: 64,
    height: 64,
    depth_or_array_layers: 1,
};

fn capture(d: &w::Device, q: &w::Queue, data: &[u8], format: T, pitch: u32, entry: &str) {
    let shader = |src: &'static str| {
        d.create_shader_module(w::ShaderModuleDescriptor {
            label: None,
            source: w::ShaderSource::Wgsl(src.into()),
        })
    };
    let pipeline = d.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: w::VertexState {
            module: &shader(VERTEX),
            entry_point: Some("vs_quay"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(w::FragmentState {
            module: &shader(include_str!("receiver.wgsl")),
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    });
    let buffer = |contents: &[u8], usage| {
        d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    };
    let materials = buffer(&[0; 64 * 128], B::STORAGE);
    let views = buffer(data, B::UNIFORM);
    let layout = pipeline.get_bind_group_layout(2);
    let bindings: Vec<_> = (0..64u64)
        .map(|i| {
            d.create_bind_group(&w::BindGroupDescriptor {
                label: None,
                layout: &layout,
                entries: &[
                    w::BindGroupEntry {
                        binding: 3,
                        resource: w::BindingResource::Buffer(w::BufferBinding {
                            buffer: &materials,
                            offset: 0,
                            // Last four rows bind a short range of a longer allocation.
                            size: w::BufferSize::new(if i < 60 { 64 * 128 } else { 32 * 128 }),
                        }),
                    },
                    w::BindGroupEntry {
                        binding: 16,
                        resource: w::BindingResource::Buffer(w::BufferBinding {
                            buffer: &views,
                            offset: i * 256,
                            size: w::BufferSize::new(256),
                        }),
                    },
                ],
            })
        })
        .collect();
    let output = d.create_texture(&w::TextureDescriptor {
        label: None,
        size: TARGET,
        dimension: w::TextureDimension::D2,
        mip_level_count: 1,
        sample_count: 1,
        format,
        usage: U::RENDER_ATTACHMENT | U::COPY_SRC,
        view_formats: &[],
    });
    let copy = d.create_buffer(&w::BufferDescriptor {
        label: None,
        size: u64::from(pitch * 64),
        usage: B::COPY_DST | B::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = d.create_command_encoder(&Default::default());
    {
        let view = output.create_view(&Default::default());
        let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
            color_attachments: &[Some(w::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Clear(w::Color::TRANSPARENT),
                    store: w::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        for (i, binding) in bindings.iter().enumerate() {
            let row = i as u32;
            pass.set_bind_group(2, binding, &[]);
            pass.draw(0..6, row * 64..(row + 1) * 64);
        }
    }
    enc.copy_texture_to_buffer(
        output.as_image_copy(),
        w::TexelCopyBufferInfo {
            buffer: &copy,
            layout: w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(pitch),
                rows_per_image: None,
            },
        },
        TARGET,
    );
    q.submit([enc.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    copy.map_async(w::MapMode::Read, .., move |ok| tx.send(ok).unwrap());
    let timeout = Duration::from_secs(10);
    d.poll(w::PollType::Wait {
        submission_index: None,
        timeout: Some(timeout),
    })
    .unwrap();
    rx.recv_timeout(timeout).unwrap().unwrap();
    io::stdout()
        .lock()
        .write_all(&copy.get_mapped_range(..).unwrap())
        .unwrap();
    copy.unmap();
}

fn main() {
    let mut data = [0u8; 64 * 256];
    let mut input = io::stdin().lock();
    input.read_exact(&mut data).unwrap();
    assert_eq!(input.read(&mut [0]).unwrap(), 0);
    let instance = w::Instance::new(w::InstanceDescriptor {
        backends: w::Backends::METAL,
        ..w::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = block_on(instance.request_adapter(&Default::default())).unwrap_or_else(|error| {
        eprintln!("UNVERIFIED no Metal adapter {error}");
        std::process::exit(2);
    });
    let info = adapter.get_info();
    eprintln!(
        "adapter={} backend={:?} wgpu=30.0.2",
        info.name, info.backend
    );
    let (d, q) = block_on(adapter.request_device(&Default::default())).unwrap();
    capture(&d, &q, &data, T::Rgba32Float, 1024, "fs_quay_probe");
    capture(&d, &q, &data, T::Rgba16Float, 512, "fs_quay_probe");
    capture(&d, &q, &data, T::Rgba16Float, 512, "fs_quay_packed");
}
