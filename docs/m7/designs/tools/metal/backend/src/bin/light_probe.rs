//! Headless fragment readback only. test_m7_light_readback.py owns inputs and verdicts.
#![forbid(unsafe_code)]

use pollster::block_on;
use std::{fs, path::Path, time::Duration};
use wgpu::{
    self as w, BindingResource as Resource, BindingType as Kind, BufferUsages as B, TextureFormat as T,
    TextureUsages as U, util::DeviceExt,
};

// One 1x1 quad per input, in a 64x128 diagnostic target. Pass a constant
// varying over each quad. Both fragment modules are the unmodified kit dumps.
const VERTEX: &str = r#"
fn position(i: u32, k: u32) -> vec4f {
    let corners = array(vec2f(0,0),vec2f(1,0),vec2f(0,1),vec2f(0,1),vec2f(1,0),vec2f(1,1));
    let p = vec2f(f32(i % 64u), f32(i / 64u)) + corners[k];
    return vec4f(p.x/32.0 - 1.0, 1.0 - p.y/64.0, 0.0, 1.0);
}
struct Pbr {
    @builtin(position) pos: vec4f,
    @location(0) nh: f32,
    @location(1) th: f32,
    @location(2) bh: f32,
    @location(3) @interpolate(flat) id: u32,
    @location(4) nv: f32,
}
@vertex fn vs_pbr(@builtin(instance_index) i: u32, @builtin(vertex_index) k: u32,
                  @location(0) h: vec4f) -> Pbr {
    return Pbr(position(i,k), h.x, h.y, h.z, i, h.w);
}
struct Cell {
    @builtin(position) pos: vec4f,
    @location(0) fraction: vec3f,
    @location(1) normal: vec3f,
    @location(2) @interpolate(flat) base: vec3u,
}
@vertex fn vs_cell(@builtin(instance_index) i: u32, @builtin(vertex_index) k: u32,
                   @location(0) f: vec3f, @location(1) n: vec3f, @location(2) base: vec3u) -> Cell {
    return Cell(position(i,k), f, n, base);
}
"#;

const TARGET: w::Extent3d = w::Extent3d {
    width: 64,
    height: 128,
    depth_or_array_layers: 1,
};
const PITCH: u32 = 64 * 16;

fn shader(d: &w::Device, src: &str) -> w::ShaderModule {
    d.create_shader_module(w::ShaderModuleDescriptor {
        label: None,
        source: w::ShaderSource::Wgsl(src.into()),
    })
}

struct Probe<'a> {
    dir: &'a Path,
    d: w::Device,
    q: w::Queue,
    vs: w::ShaderModule,
}

type Binding<'a> = (u32, Kind, Resource<'a>);

impl Probe<'_> {
    fn input(&self, name: &str, size: usize) -> Vec<u8> {
        let path = self.dir.join(name);
        assert_eq!(fs::metadata(&path).unwrap().len(), size as u64, "{name}");
        fs::read(path).unwrap()
    }

    fn fragment(&self, name: &str) -> w::ShaderModule {
        let code = fs::read_to_string(self.dir.join(name)).unwrap();
        let core = include_str!("../../../../render_core_v2.rs");
        assert!(
            core.contains(&format!("source: r#\"{code}\"#,")),
            "stale or altered fragment"
        );
        shader(&self.d, &code)
    }

    fn buffer(&self, contents: &[u8], usage: B) -> w::Buffer {
        self.d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: None,
            contents,
            usage,
        })
    }

    fn image(&self, file: &str, format: T, [width, height, depth]: [u32; 3]) -> w::TextureView {
        let size = w::Extent3d {
            width,
            height,
            depth_or_array_layers: depth,
        };
        let tex = self.d.create_texture(&w::TextureDescriptor {
            label: None,
            size,
            format,
            dimension: if depth == 1 {
                w::TextureDimension::D2
            } else {
                w::TextureDimension::D3
            },
            mip_level_count: 1,
            sample_count: 1,
            usage: U::TEXTURE_BINDING | U::COPY_DST,
            view_formats: &[],
        });
        self.q.write_texture(
            tex.as_image_copy(),
            &self.input(file, (width * height * depth * 4) as usize),
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            size,
        );
        tex.create_view(&Default::default())
    }

    fn run(&self, tag: &str, fs: &w::ShaderModule, entry: &str, slots: &[&[Binding]]) {
        let (stride, vs, attrs): (u64, _, &[_]) = if entry == "fs_gi1_zh2_eval" {
            (
                36,
                "vs_cell",
                &w::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Uint32x3],
            )
        } else {
            (16, "vs_pbr", &w::vertex_attr_array![0 => Float32x4])
        };
        let inputs = fs::read(self.dir.join(format!("{vs}.bin"))).unwrap();
        let count = inputs.len() as u64 / stride;
        assert!(count > 0 && count <= 8192 && count * stride == inputs.len() as u64);
        let vertices = self.buffer(&inputs, B::VERTEX);
        // Explicit empty layouts fill unused groups before G2 and G3.
        let mut layouts = Vec::new();
        let mut groups = Vec::new();
        for group in slots {
            let layout = self.d.create_bind_group_layout(&w::BindGroupLayoutDescriptor {
                label: None,
                entries: &group
                    .iter()
                    .map(|&(binding, ty, _)| w::BindGroupLayoutEntry {
                        binding,
                        visibility: w::ShaderStages::FRAGMENT,
                        ty,
                        count: None,
                    })
                    .collect::<Vec<_>>(),
            });
            groups.push(
                self.d.create_bind_group(&w::BindGroupDescriptor {
                    label: None,
                    layout: &layout,
                    entries: &group
                        .iter()
                        .map(|(binding, _, resource)| w::BindGroupEntry {
                            binding: *binding,
                            resource: resource.clone(),
                        })
                        .collect::<Vec<_>>(),
                }),
            );
            layouts.push(layout);
        }
        let layout = self.d.create_pipeline_layout(&w::PipelineLayoutDescriptor {
            bind_group_layouts: &layouts.iter().map(Some).collect::<Vec<_>>(),
            ..Default::default()
        });
        let pipeline = self.d.create_render_pipeline(&w::RenderPipelineDescriptor {
            label: Some(tag),
            layout: Some(&layout),
            vertex: w::VertexState {
                module: &self.vs,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[Some(w::VertexBufferLayout {
                    array_stride: stride,
                    step_mode: w::VertexStepMode::Instance,
                    attributes: attrs,
                })],
            },
            fragment: Some(w::FragmentState {
                module: fs,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(T::Rgba32Float.into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let target = self.d.create_texture(&w::TextureDescriptor {
            label: Some(tag),
            size: TARGET,
            dimension: w::TextureDimension::D2,
            mip_level_count: 1,
            sample_count: 1,
            format: T::Rgba32Float,
            usage: U::RENDER_ATTACHMENT | U::COPY_SRC,
            view_formats: &[],
        });
        let copy = self.d.create_buffer(&w::BufferDescriptor {
            label: Some(tag),
            size: u64::from(PITCH * TARGET.height),
            usage: B::COPY_DST | B::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.d.create_command_encoder(&Default::default());
        {
            let view = target.create_view(&Default::default());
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
            for (i, group) in groups.iter().enumerate() {
                pass.set_bind_group(i as u32, group, &[]);
            }
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.draw(0..6, 0..count as u32);
        }
        enc.copy_texture_to_buffer(
            target.as_image_copy(),
            w::TexelCopyBufferInfo {
                buffer: &copy,
                layout: w::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(PITCH),
                    rows_per_image: None,
                },
            },
            TARGET,
        );
        self.q.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        copy.map_async(w::MapMode::Read, .., move |ok| tx.send(ok).unwrap());
        let timeout = Duration::from_secs(10);
        self.d
            .poll(w::PollType::Wait {
                submission_index: None,
                timeout: Some(timeout),
            })
            .unwrap();
        rx.recv_timeout(timeout).unwrap().unwrap();
        {
            let bytes = copy.get_mapped_range(..).unwrap();
            let end = count as usize * 16;
            assert!(bytes[end..].iter().all(|&b| b == 0), "writes past active pixels");
            fs::write(self.dir.join(format!("{tag}.rgba32")), &bytes[..end]).unwrap();
        }
        copy.unmap();
        println!("readback {tag}: {count} pixels");
    }

    fn draw(&self) {
        let storage = Kind::Buffer {
            ty: w::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let texture = |view_dimension| Kind::Texture {
            sample_type: w::TextureSampleType::Float { filterable: true },
            view_dimension,
            multisampled: false,
        };
        let pbr = self.fragment("r11_pbr_vfx_ui_v2.wgsl");
        let rom = self.image("dfg.rg16f", T::Rg16Float, [32, 32, 1]);
        let count = fs::metadata(self.dir.join("vs_pbr.bin")).unwrap().len() as usize / 16;
        assert!(count <= 8192);
        let mut data = self.input("materials.bin", count * 128);
        let correct = self.buffer(&data, B::STORAGE);
        let material = [(3, storage, correct.as_entire_binding())];
        self.run("ml", &pbr, "fs_pbr_vfx_ui_v2", &[&[], &[], &material]);
        // Adverse control. Supply rotation cosine as strength.
        for mat in data.chunks_exact_mut(128) {
            mat.copy_within(64..68, 60);
        }
        let wrong = self.buffer(&data, B::STORAGE);
        self.run(
            "cosine",
            &pbr,
            "fs_pbr_vfx_ui_v2",
            &[&[], &[], &[(3, storage, wrong.as_entire_binding())]],
        );
        for (tag, filter) in [
            ("lut", w::FilterMode::Linear),
            ("nearest", w::FilterMode::Nearest),
        ] {
            let sampler = self.d.create_sampler(&w::SamplerDescriptor {
                min_filter: filter,
                mag_filter: filter,
                ..Default::default()
            });
            self.run(
                tag,
                &pbr,
                "fs_pbr_vfx_ui_lut_v2",
                &[
                    &[(
                        16,
                        Kind::Sampler(w::SamplerBindingType::Filtering),
                        Resource::Sampler(&sampler),
                    )],
                    &[],
                    &material,
                    &[(
                        4,
                        texture(w::TextureViewDimension::D2),
                        Resource::TextureView(&rom),
                    )],
                ],
            );
        }
        let gi = self.fragment("r7_gi1_v3_zh2_chebyshev.wgsl");
        let rgb = self.image("gi.rgb", T::Rgb9e5Ufloat, [32, 36, 32]);
        let dir = self.image("gi.dir", T::Rgba8Snorm, [32, 36, 32]);
        let mut moments = self.input("moments.bin", (12288 + 5) * 4);
        for tag in ["c0", "misaligned"] {
            if tag == "misaligned" {
                moments[20..].rotate_right(4);
            }
            let words = self.buffer(&moments, B::STORAGE);
            self.run(
                tag,
                &gi,
                "fs_gi1_zh2_eval",
                &[&[
                    (2, storage, words.as_entire_binding()),
                    (
                        12,
                        texture(w::TextureViewDimension::D3),
                        Resource::TextureView(&rgb),
                    ),
                    (
                        29,
                        texture(w::TextureViewDimension::D3),
                        Resource::TextureView(&dir),
                    ),
                ]],
            );
        }
    }
}

fn main() {
    let arg = std::env::args_os()
        .nth(1)
        .expect("expected lighting fixture directory");
    let dir = Path::new(&arg);
    let complete = dir.join("device.txt");
    assert!(!complete.exists(), "use a fresh fixture directory for each run");
    let instance = w::Instance::new(w::InstanceDescriptor {
        backends: w::Backends::METAL,
        ..w::InstanceDescriptor::new_without_display_handle()
    });
    let a =
        block_on(instance.request_adapter(&w::RequestAdapterOptions::default())).unwrap_or_else(|error| {
            eprintln!("UNVERIFIED no Metal adapter: {error}");
            std::process::exit(2);
        });
    let info = a.get_info();
    let report = format!("adapter={} backend={:?} wgpu=30.0.2", info.name, info.backend);
    println!("{report}");
    let (d, q) = block_on(a.request_device(&Default::default())).unwrap();
    let vs = shader(&d, VERTEX);
    Probe { dir, d, q, vs }.draw();
    fs::write(complete, report).unwrap();
}
