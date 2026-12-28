//! Shared Metal probe helpers. The locked build is staged outside the design kit.
use std::time::Duration;
use wgpu::{self as w, BufferUsages as B, TextureFormat as F, TextureUsages as U};

pub fn buffer(d: &w::Device, size: u64, usage: B) -> w::Buffer {
    d.create_buffer(&w::BufferDescriptor {
        label: None,
        size,
        usage,
        mapped_at_creation: false,
    })
}
pub fn extent(width: u32, height: u32) -> w::Extent3d {
    w::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}
pub fn texture(d: &w::Device, width: u32, height: u32, format: F, usage: U) -> w::Texture {
    d.create_texture(&w::TextureDescriptor {
        label: None,
        size: extent(width, height),
        mip_level_count: 1,
        sample_count: 1,
        dimension: w::TextureDimension::D2,
        format,
        usage: usage | U::RENDER_ATTACHMENT,
        view_formats: &[],
    })
}

pub struct Gpu {
    pub device: w::Device,
    pub queue: w::Queue,
    module: w::ShaderModule,
}
impl Gpu {
    pub fn open(label: &str, shader: &'static str) -> Self {
        let i = w::Instance::new(w::InstanceDescriptor {
            backends: w::Backends::METAL,
            ..w::InstanceDescriptor::new_without_display_handle()
        });
        let a = pollster::block_on(i.request_adapter(&Default::default()))
            .expect("Metal adapter required");
        let (device, queue) = pollster::block_on(a.request_device(&Default::default())).unwrap();
        let module = device.create_shader_module(w::ShaderModuleDescriptor {
            label: Some(label),
            source: w::ShaderSource::Wgsl(shader.into()),
        });
        eprintln!("{} {:?}", a.get_info().name, a.get_info().backend);
        Self {
            device,
            queue,
            module,
        }
    }
    pub fn wait(&self) {
        self.device
            .poll(w::PollType::Wait {
                submission_index: None,
                timeout: Some(Duration::from_secs(30)),
            })
            .unwrap();
    }
    pub fn read(&self, b: &w::Buffer) -> Vec<u8> {
        let (tx, rx) = std::sync::mpsc::channel();
        b.map_async(w::MapMode::Read, .., move |ok| tx.send(ok).unwrap());
        self.wait();
        rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        let bytes = b.get_mapped_range(..).unwrap().to_vec();
        b.unmap();
        bytes
    }
    pub fn pipeline(&self, entry: &str, format: F) -> w::RenderPipeline {
        self.device
            .create_render_pipeline(&w::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: w::VertexState {
                    module: &self.module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(w::FragmentState {
                    module: &self.module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
    }
}

pub fn destination(dst: &w::Buffer, offset: u64, stride: u32) -> w::TexelCopyBufferInfo<'_> {
    w::TexelCopyBufferInfo {
        buffer: dst,
        layout: w::TexelCopyBufferLayout {
            offset,
            bytes_per_row: Some(stride),
            rows_per_image: None,
        },
    }
}

pub fn draw(
    group: &w::BindGroup,
    enc: &mut w::CommandEncoder,
    pipe: &w::RenderPipeline,
    view: &w::TextureView,
) {
    let attach = w::RenderPassColorAttachment {
        view,
        depth_slice: None,
        resolve_target: None,
        ops: w::Operations {
            load: w::LoadOp::Clear(w::Color::TRANSPARENT),
            store: w::StoreOp::Store,
        },
    };
    let mut pass = enc.begin_render_pass(&w::RenderPassDescriptor {
        label: None,
        color_attachments: &[Some(attach)],
        ..Default::default()
    });
    pass.set_pipeline(pipe);
    pass.set_bind_group(0, group, &[]);
    pass.draw(0..3, 0..1);
}

pub fn strip_digest(bytes: &[u8], count: usize, allow_zero: bool) -> u64 {
    assert_eq!(bytes.len(), 256 * count);
    let mut digest = 0u64;
    for pixel in bytes.chunks_exact(8) {
        assert_eq!(&pixel[6..], [0, 60]);
        for value in pixel[..6].chunks_exact(2) {
            let bits = u16::from_le_bytes(value.try_into().unwrap());
            assert!(bits < 0x7c00 && (allow_zero || bits > 0));
        }
        digest = digest.wrapping_mul(911) ^ u64::from_le_bytes(pixel.try_into().unwrap());
    }
    digest
}
