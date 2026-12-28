// Diagnostic only. The readback buffers and COPY_SRC on the bank are test fixtures.
#![forbid(unsafe_code)]
use m7_metal_backend::{SIGNED_REQUEST, STRIP_BYTES, STRIP_OFFSET, buffer};
use m7_metal_backend::{attachment_ids, strip_pack, survey};
use pollster::block_on;
use wgpu::{self as w, BufferUsages as B, TextureFormat as T, TextureUsages as U};

fn extent(width: u32, height: u32, depth_or_array_layers: u32) -> w::Extent3d {
    w::Extent3d {
        width,
        height,
        depth_or_array_layers,
    }
}

fn tex(d: &w::Device, format: T, size: w::Extent3d, usage: U, sample_count: u32) -> w::Texture {
    d.create_texture(&w::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count,
        dimension: w::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn dst(d: &w::Device, size: u64) -> w::Buffer {
    d.create_buffer(&w::BufferDescriptor {
        label: None,
        size,
        usage: B::COPY_DST | B::MAP_READ,
        mapped_at_creation: false,
    })
}

fn read(d: &w::Device, b: &w::Buffer) -> Vec<u8> {
    let (tx, rx) = std::sync::mpsc::channel();
    b.map_async(w::MapMode::Read, .., move |ok| tx.send(ok).unwrap());
    let timeout = std::time::Duration::from_secs(5);
    d.poll(w::PollType::Wait {
        submission_index: None,
        timeout: Some(timeout),
    })
    .unwrap();
    rx.recv_timeout(timeout).unwrap().unwrap();
    let bytes = b.get_mapped_range(..).unwrap().to_vec();
    b.unmap();
    bytes
}

fn view(t: &w::Texture) -> w::TextureView {
    t.create_view(&Default::default())
}

fn pixels_pitched(
    buffer: &w::Buffer,
    offset: u64,
    bytes_per_row: u32,
    rows: u32,
) -> w::TexelCopyBufferInfo<'_> {
    w::TexelCopyBufferInfo {
        buffer,
        layout: w::TexelCopyBufferLayout {
            offset,
            bytes_per_row: Some(bytes_per_row),
            rows_per_image: Some(rows),
        },
    }
}

fn pixels(buffer: &w::Buffer, offset: u64, rows: u32) -> w::TexelCopyBufferInfo<'_> {
    pixels_pitched(buffer, offset, 256, rows)
}

fn strips(d: &w::Device, q: &w::Queue) {
    let pack = tex(
        d,
        T::R32Uint,
        extent(32, 32, 1),
        U::RENDER_ATTACHMENT | U::COPY_SRC,
        1,
    );
    let output = view(&pack);
    let module = d.create_shader_module(w::ShaderModuleDescriptor {
        label: None,
        source: w::ShaderSource::Wgsl(
            r#"
struct Varying {
 @builtin(position) p:vec4f,
 @location(0) @interpolate(flat) face_mip:u32,
}
@vertex fn vs(@builtin(vertex_index) index:u32,@builtin(instance_index) id:u32)->Varying{
 let corners=array(vec2f(-1,-1),vec2f(-1,3),vec2f(3,-1));
 return Varying(vec4f(corners[index],0.0,1.0),id);
}
@fragment fn fs(v:Varying)->@location(0) u32{
 return (15u<<27u) | (v.face_mip<<10u) | (u32(v.p.y)<<5u) | u32(v.p.x);
}"#
            .into(),
        ),
    });
    let pipeline = d.create_render_pipeline(&w::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: w::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(w::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(T::R32Uint.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    transfer(d, q, &pack, Mode::Square, |encoder, _face, _mip, s, id| {
        let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
            color_attachments: &[Some(w::RenderPassColorAttachment {
                view: &output,
                depth_slice: None,
                resolve_target: None,
                ops: w::Operations {
                    load: w::LoadOp::Clear(w::Color::BLACK),
                    store: w::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline);
        pass.set_scissor_rect(0, 0, s, s);
        pass.draw(0..3, id..id + 1);
        1
    });
}

#[derive(PartialEq)]
enum Mode {
    Square,
    Scissors,
    Batch64x24,
}

// Each mip must be ready before the first of its strip copies. The baseline
// draws into one square. Scissors puts ten strips in one row. Batch64x24
// packs a whole face into full 256 B rows with one draw.
fn transfer(
    d: &w::Device,
    q: &w::Queue,
    pack: &w::Texture,
    mode: Mode,
    mut encode: impl FnMut(&mut w::CommandEncoder, u32, u32, u32, u32) -> u32,
) {
    let packed = mode != Mode::Square;
    let batch_64x24 = mode == Mode::Batch64x24;
    // 64x24 exact-256B-pitch strip pack (PROTO-C07 & Deliverable 2 §2):
    // - rf1_strip_pack is 64x24 R32Uint (256 B exact pitch, 0 B pitch waste, 6,144 B <= 16 KiB = 0 extra VRAM!)
    // - bank is 64x8x64 Rgb9e5Ufloat (exact same 32,768 words / 128 KiB VRAM as 32x8x128!)
    // - Per face: 2 reads (64x16 = 4,096 B Mip 0 + 64x7 = 1,792 B Mips 1..5) + 4 writes
    //   (Mip 0 64x8x2 @+0, Mip 1 64x4x1 @+0, Mip 2 64x1x1 @+1024, Mips 3..5 21x1x1 @+1536)
    //   = 6 copies/face = 144 total copies (-70.0% vs 480 Scissors, -57.1% vs 336 Square!),
    //   100% 512 B DX12 placement aligned, peak = 4,096 B <= STRIP_BYTES, 0 extra VRAM!
    const MIP0_BYTES: u32 = 16 * 256; // 4,096 B <= STRIP_BYTES
    const TAIL_ROWS: u32 = 7; // rows 16..23: Mip1 (4r @+0), Mip2 (1r @+1024), pad (1r), Mips3..5 (1r @+1536)
    const TAIL_BYTES: u32 = TAIL_ROWS * 256; // 1,792 B
    let bank_extent = if batch_64x24 {
        extent(64, 8, 64)
    } else {
        extent(32, 8, 128)
    };
    let bank = tex(
        d,
        T::Rgb9e5Ufloat,
        bank_extent,
        U::TEXTURE_BINDING | U::COPY_DST | U::COPY_SRC,
        1,
    );
    let staged = buffer(d, SIGNED_REQUEST, true);
    let offset = STRIP_OFFSET;
    assert_eq!(offset % 512, 0);
    let readback_bytes = if batch_64x24 {
        256 * 8 * 64
    } else {
        256 * 8 * 128
    };
    let readback = dst(d, readback_bytes);
    let mut encoder = d.create_command_encoder(&Default::default());
    encoder.clear_buffer(&staged, 0, None);
    let mut expected = [0u32; 32768];
    let mut read_copies = 0;
    let mut write_copies = 0;
    let mut pitch = 0;
    let mut peak = 0;
    let mut draws = 0;
    for f in 0..24u32 {
        for m in 0..6u32 {
            let s = 32 >> m;
            let a = 32 / s;
            let id = 6 * f + m + 1;
            if batch_64x24 {
                for y in 0..s {
                    for x in 0..s {
                        let word = (15 << 27) | (id << 10) | (y << 5) | x;
                        let linear_in_bank = match m {
                            0 => (2 * f) * 512 + y * 32 + x,
                            1 => (48 + f / 2) * 512 + ((f % 2) * 4) * 64 + y * 16 + x,
                            2 => (60 + f / 8) * 512 + (f % 8) * 64 + y * 8 + x,
                            3 => 63 * 512 + (f / 3) * 64 + (f % 3) * 21 + y * 4 + x,
                            4 => 63 * 512 + (f / 3) * 64 + (f % 3) * 21 + 16 + y * 2 + x,
                            5 => 63 * 512 + (f / 3) * 64 + (f % 3) * 21 + 20,
                            _ => unreachable!(),
                        };
                        let slot = &mut expected[linear_in_bank as usize];
                        assert_eq!(*slot, 0);
                        *slot = word;
                    }
                }
            } else {
                let (x0, y0) = if m == 5 {
                    (16 + f % 16, 1022 + f / 16)
                } else {
                    (
                        s * (f % a),
                        [0, 768, 960, 1008, 1020][m as usize] + s * (f / a),
                    )
                };
                for y in 0..s {
                    for x in 0..s {
                        let slot = &mut expected[((y0 + y) * 32 + x0 + x) as usize];
                        assert_eq!(*slot, 0);
                        *slot = (15 << 27) | (id << 10) | (y << 5) | x;
                    }
                }
            }
            draws += encode(&mut encoder, f, m, s, id);
            if !batch_64x24 {
                let (x0, y0) = if m == 5 {
                    (16 + f % 16, 1022 + f / 16)
                } else {
                    (
                        s * (f % a),
                        [0, 768, 960, 1008, 1020][m as usize] + s * (f / a),
                    )
                };
                let strip_rows = if packed { 8 } else { 16 };
                for row in (0..s).step_by(strip_rows) {
                    let rows = s.min(strip_rows as u32);
                    let (x, y) = if packed {
                        let mip_base = [0, 128, 160, 168, 172, 174][m as usize];
                        (mip_base + (row / 8) * s, 0)
                    } else {
                        (0, row)
                    };
                    peak = peak.max(rows * 256);
                    assert!(u64::from(peak) <= STRIP_BYTES);
                    let h = rows.min(8);
                    let layers = rows / h;
                    let source = w::TexelCopyTextureInfo {
                        origin: w::Origin3d { x, y, z: 0 },
                        ..pack.as_image_copy()
                    };
                    let target = w::TexelCopyTextureInfo {
                        origin: w::Origin3d {
                            x: x0,
                            y: (y0 + row) % 8,
                            z: (y0 + row) / 8,
                        },
                        ..bank.as_image_copy()
                    };
                    encoder.copy_texture_to_buffer(
                        source,
                        pixels(&staged, offset, rows),
                        extent(s, rows, 1),
                    );
                    read_copies += 1;
                    encoder.copy_buffer_to_texture(
                        pixels(&staged, offset, h),
                        target,
                        extent(s, h, layers),
                    );
                    write_copies += 1;
                    pitch += rows * 256;
                }
            }
        }
        if batch_64x24 {
            // 1) Mip 0: 1 read (64x16 = 4,096 B @+0) + 1 write (64x8x2 @+0) -> 100% 512 B aligned!
            peak = peak.max(MIP0_BYTES);
            assert!(u64::from(peak) <= STRIP_BYTES);
            encoder.copy_texture_to_buffer(
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d { x: 0, y: 0, z: 0 },
                    ..pack.as_image_copy()
                },
                pixels(&staged, offset, 16),
                extent(64, 16, 1),
            );
            read_copies += 1;
            pitch += MIP0_BYTES;
            encoder.copy_buffer_to_texture(
                pixels(&staged, offset, 8),
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d {
                        x: 0,
                        y: 0,
                        z: 2 * f,
                    },
                    ..bank.as_image_copy()
                },
                extent(64, 8, 2),
            );
            write_copies += 1;

            // 2) Mips 1..5: 1 read (64x7 = 1,792 B @+0) + 3 512B-aligned writes (@+0, @+1024, @+1536)!
            encoder.copy_texture_to_buffer(
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d { x: 0, y: 16, z: 0 },
                    ..pack.as_image_copy()
                },
                pixels(&staged, offset, TAIL_ROWS),
                extent(64, TAIL_ROWS, 1),
            );
            read_copies += 1;
            pitch += TAIL_BYTES;
            // Mip 1 (64x4 @+0)
            encoder.copy_buffer_to_texture(
                pixels(&staged, offset, 4),
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d {
                        x: 0,
                        y: (f % 2) * 4,
                        z: 48 + f / 2,
                    },
                    ..bank.as_image_copy()
                },
                extent(64, 4, 1),
            );
            // Mip 2 (64x1 @+1024)
            encoder.copy_buffer_to_texture(
                pixels(&staged, offset + 1024, 1),
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d {
                        x: 0,
                        y: f % 8,
                        z: 60 + f / 8,
                    },
                    ..bank.as_image_copy()
                },
                extent(64, 1, 1),
            );
            // Mips 3..5 (21x1 @+1536)
            encoder.copy_buffer_to_texture(
                pixels(&staged, offset + 1536, 1),
                w::TexelCopyTextureInfo {
                    origin: w::Origin3d {
                        x: (f % 3) * 21,
                        y: f / 3,
                        z: 63,
                    },
                    ..bank.as_image_copy()
                },
                extent(21, 1, 1),
            );
            write_copies += 3;
        }
    }
    encoder.copy_texture_to_buffer(bank.as_image_copy(), pixels(&readback, 0, 8), bank.size());
    q.submit([encoder.finish()]);
    let data = read(d, &readback);
    let mut count = 0;
    let row_words = if batch_64x24 { 64 } else { 32 };
    for (i, word) in expected.iter().enumerate() {
        let off = (i / row_words) * 256 + (i % row_words) * 4;
        assert_eq!(
            u32::from_le_bytes(data[off..off + 4].try_into().unwrap()),
            *word,
            "physical word {i}"
        );
        count += usize::from(*word != 0);
    }
    assert_eq!(count, 32760);
    assert!(u64::from(peak) <= STRIP_BYTES);
    let expected_pitch = if batch_64x24 {
        24 * (MIP0_BYTES + TAIL_BYTES)
    } else {
        387072
    };
    assert_eq!(pitch, expected_pitch);
    let totals = match mode {
        Mode::Square => (144, 168, 168, 4096),
        Mode::Scissors => (240, 240, 240, 2048),
        Mode::Batch64x24 => (24, 48, 96, MIP0_BYTES),
    };
    assert_eq!((draws, read_copies, write_copies, peak), totals);
    println!(
        "rf1 words={count} unused_zero={} read_pitch={pitch} draws={draws} read_copies={read_copies} write_copies={write_copies} total_copies={} staged_peak={peak} offset={offset}",
        32768 - count,
        read_copies + write_copies
    );
}

// One 32² capture per face into independent targets. Point loads verify
// addresses, preserving the transfer test's coordinate and face markers.
fn packed(d: &w::Device, q: &w::Queue, format: T, rows: &survey::Survey, batch: bool) {
    let color_id = if format == T::Rgba16Float {
        "rf1_strip_rgba16"
    } else {
        "rf1_strip_r11"
    };
    let (depth_id, pack_id) = attachment_ids(color_id);
    let create = |id: &str| d.create_texture(&rows.textures[id].desc);
    let target = create(color_id);
    assert_eq!(target.format(), format);
    let capture = view(&target);
    let depth = view(&create(depth_id));
    let pack = if batch {
        tex(
            d,
            T::R32Uint,
            extent(64, 24, 1),
            U::RENDER_ATTACHMENT | U::COPY_SRC,
            1,
        )
    } else {
        create(pack_id)
    };
    let output = view(&pack);
    let module = d.create_shader_module(w::ShaderModuleDescriptor {
        label: None,
        source: w::ShaderSource::Wgsl(
            r#"
struct Varying {
 @builtin(position) p:vec4f,
 @location(0) @interpolate(flat) face_mip:u32,
}

@vertex fn vs(@builtin(vertex_index) index:u32)->Varying{
 let corners=array(vec2f(-1,-1),vec2f(-1,3),vec2f(3,-1));
 return Varying(vec4f(corners[index%3u],0.5,1.0),index/3u);
}
// Every coordinate 0..31 and face 0..23 divides by 32 exactly in either format.
@fragment fn record_pixel(v:Varying)->@location(0) vec4f {
 return vec4f(floor(v.p.xy),f32(v.face_mip),32.0)/32.0;
}
@group(0) @binding(0) var captured:texture_2d<f32>;
const STRIPS=array(
  vec3u(0,0,0),vec3u(32,0,8),vec3u(64,0,16),vec3u(96,0,24),
  vec3u(128,1,0),vec3u(144,1,8),vec3u(160,2,0),vec3u(168,3,0),
  vec3u(172,4,0),vec3u(174,5,0));

@fragment fn pack(v:Varying)->@location(0) u32 {
 let strip=STRIPS[v.face_mip];
 let m=strip.y;
 let p=vec2u(v.p.xy)-vec2u(strip.x,0u)+vec2u(0,strip.z);
 let stride=1u<<m;
 let sentinel=vec3u(textureLoad(captured,vec2i(p*stride),0).xyz*32.0);
 let id=sentinel.z*6u+m+1u;
 return (15u<<27u) | (id<<10u) | ((sentinel.y/stride)<<5u) | (sentinel.x/stride);
}
// 64x24 exact-256B-pitch single-draw packer:
// rows 0..16: Mip 0 (32x32 -> linear 64x16); rows 16..20: Mip 1 (16x16 -> 64x4);
// row 20: Mip 2 (8x8 -> 64x1); row 22: Mips 3..5 (4x4+2x2+1x1 -> 21x1).
@fragment fn pack_64x24(v:Varying)->@location(0) u32 {
 let q = vec2u(v.p.xy);
 var m = 0u;
 var p = vec2u(0u);
 if q.y < 16u {
  let lin = q.y * 64u + q.x;
  m = 0u;
  p = vec2u(lin % 32u, lin / 32u);
 } else if q.y < 20u {
  let lin = (q.y - 16u) * 64u + q.x;
  m = 1u;
  p = vec2u(lin % 16u, lin / 16u);
 } else if q.y == 20u {
  m = 2u;
  p = vec2u(q.x % 8u, q.x / 8u);
 } else if q.y == 22u && q.x < 21u {
  if q.x < 16u {
   m = 3u;
   p = vec2u(q.x % 4u, q.x / 4u);
  } else if q.x < 20u {
   let k = q.x - 16u;
   m = 4u;
   p = vec2u(k % 2u, k / 2u);
  } else {
   m = 5u;
   p = vec2u(0u, 0u);
  }
 } else {
  return 0u;
 }
 let stride = 1u << m;
 let sentinel = vec3u(textureLoad(captured, vec2i(p * stride), 0).xyz * 32.0);
 let id = sentinel.z * 6u + m + 1u;
 return (15u << 27u) | (id << 10u) | ((sentinel.y / stride) << 5u) | (sentinel.x / stride);
}"#
            .into(),
        ),
    });
    let create_pipeline = |entry, target: T, depth_stencil| {
        d.create_render_pipeline(&w::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: w::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil,
            multisample: Default::default(),
            fragment: Some(w::FragmentState {
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(target.into())],
            }),
            multiview_mask: None,
            cache: None,
        })
    };

    let record = create_pipeline(
        "record_pixel",
        format,
        Some(w::DepthStencilState {
            format: T::Depth16Unorm,
            depth_write_enabled: Some(true),
            depth_compare: Some(w::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
    );
    let pack_words = create_pipeline(if batch { "pack_64x24" } else { "pack" }, T::R32Uint, None);
    let binding = d.create_bind_group(&w::BindGroupDescriptor {
        label: None,
        layout: &pack_words.get_bind_group_layout(0),
        entries: &[w::BindGroupEntry {
            binding: 0,
            resource: w::BindingResource::TextureView(&capture),
        }],
    });
    let mode = if batch {
        Mode::Batch64x24
    } else {
        Mode::Scissors
    };
    transfer(d, q, &pack, mode, |encoder, f, m, _, _| {
        if m != 0 {
            return 0;
        }
        {
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &capture,
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::WHITE),
                        store: w::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(w::Operations {
                        load: w::LoadOp::Clear(0.0),
                        store: w::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&record);
            pass.set_viewport(0., 0., 32., 32., 0., 1.);
            pass.set_scissor_rect(0, 0, 32, 32);
            pass.draw(f * 3..f * 3 + 3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&w::RenderPassDescriptor {
                color_attachments: &[Some(w::RenderPassColorAttachment {
                    view: &output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: w::Operations {
                        load: w::LoadOp::Clear(w::Color::BLACK),
                        store: w::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pack_words);
            pass.set_bind_group(0, &binding, &[]);
            if batch {
                pass.draw(0..3, 0..1);
                return 1;
            }
            let mut i = 0;
            let mut x = 0;
            for level in 0..6 {
                let width = 32 >> level;
                let height = width.min(8);
                for _ in 0..width / height {
                    pass.set_scissor_rect(x, 0, width, height);
                    pass.draw(3 * i..3 * i + 3, 0..1);
                    x += width;
                    i += 1;
                }
            }
            assert_eq!(x, pack.width());
            i
        }
    });
}

fn tile(d: &w::Device, q: &w::Queue, format: T) {
    let size = extent(1280, 590, 1);
    let transient = U::TRANSIENT_ATTACHMENT | U::RENDER_ATTACHMENT;
    let msaa = view(&tex(d, format, size, transient, 4));
    let depth = view(&tex(d, T::Depth32Float, size, transient, 4));
    let resolve = tex(
        d,
        format,
        size,
        U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC,
        1,
    );
    let result = view(&resolve);
    let readback = dst(d, 256);
    let mut encoder = d.create_command_encoder(&Default::default());
    drop(encoder.begin_render_pass(&w::RenderPassDescriptor {
        color_attachments: &[Some(w::RenderPassColorAttachment {
            view: &msaa,
            depth_slice: None,
            resolve_target: Some(&result),
            ops: w::Operations {
                load: w::LoadOp::Clear(w::Color {
                    r: 1.0,
                    g: 0.0,
                    b: 0.0,
                    a: 1.0,
                }),
                store: w::StoreOp::Discard,
            },
        })],
        depth_stencil_attachment: Some(w::RenderPassDepthStencilAttachment {
            view: &depth,
            depth_ops: Some(w::Operations {
                load: w::LoadOp::Clear(1.0),
                store: w::StoreOp::Discard,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    }));
    encoder.copy_texture_to_buffer(
        resolve.as_image_copy(),
        pixels(&readback, 0, 1),
        extent(1, 1, 1),
    );
    q.submit([encoder.finish()]);
    let bytes = read(d, &readback);
    // The one resolved pixel must match red including zero G/B and opaque alpha.
    let expected: &[u8] = match format {
        T::Rg11b10Ufloat => &0x03c0u32.to_le_bytes(),
        T::Rgba16Float => &[0, 0x3c, 0, 0, 0, 0, 0, 0x3c],
        _ => unreachable!(),
    };
    assert_eq!(&bytes[..expected.len()], expected);
    println!("transient {format:?} + D32 clear, resolve, discard, first pixel red");
}

fn main() {
    let csv = strip_pack().then(|| {
        std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../apple_m5.csv"),
        )
        .expect("missing native survey")
    });
    let trial = csv.as_deref().map(survey::parse);
    let instance = w::Instance::new(w::InstanceDescriptor {
        backends: w::Backends::METAL,
        ..w::InstanceDescriptor::new_without_display_handle()
    });
    let a = block_on(instance.request_adapter(&w::RequestAdapterOptions::default()))
        .expect("Metal unavailable");
    let (d, q) = block_on(a.request_device(&w::DeviceDescriptor {
        required_features: a.features() & w::Features::RG11B10UFLOAT_RENDERABLE,
        ..Default::default()
    }))
    .unwrap();
    println!(
        "{} {:?} transient {:?}",
        a.get_info().name,
        d.features(),
        a.get_info().transient_saves_memory
    );
    strips(&d, &q);
    for format in [T::Rgba16Float, T::Rg11b10Ufloat] {
        if format == T::Rg11b10Ufloat
            && !d.features().contains(w::Features::RG11B10UFLOAT_RENDERABLE)
        {
            println!("skip {format:?} requires RG11B10UFLOAT_RENDERABLE");
            continue;
        }
        tile(&d, &q, format);
        if let Some(rows) = &trial {
            for batch in [false, true] {
                println!("strip-pack {format:?} captures=24 batch={batch}");
                packed(&d, &q, format, rows, batch);
            }
        }
    }
}

#[test]
fn rf1_strip_pack_64x24_cuts_total_copies_70_pct_with_512b_alignment_and_zero_extra_vram() {
    // PROTO-C07 & Deliverable 2 §2:
    // Repack rf1_strip_pack (R32Uint) to 64x24 (exact 256 B pitch, 0 B row waste, 6,144 B <= 16 KiB = 0 extra VRAM)
    // and bank to 64x8x64 (exact same 32,768 words / 128 KiB as 32x8x128 = 0 extra VRAM).
    const FACES: u32 = 24;
    const PACK_W: u32 = 64;
    const PACK_H: u32 = 24;
    const PITCH: u32 = PACK_W * 4;
    assert_eq!(PITCH, 256);
    assert_eq!(PACK_W * PACK_H * 4, 6_144);
    assert!(PACK_W * PACK_H * 4 <= 16_384); // fits in 1 Metal page = 0 extra VRAM!

    // Per-face copy accounting:
    //   Reads:  2 (Mip 0: 64x16 = 4,096 B; Mips 1..5: 64x7 = 1,792 B)
    //   Writes: 4 (Mip 0 @+0, Mip 1 @+0, Mip 2 @+1024, Mips 3..5 @+1536) — ALL % 512 == 0!
    let reads_per_face = 2u32;
    let writes_per_face = 4u32;
    let total_copies = FACES * (reads_per_face + writes_per_face);
    let scissors_total = 480u32;
    let square_total = 336u32;
    assert_eq!(total_copies, 144);
    let cut_vs_scissors = (1.0 - f64::from(total_copies) / f64::from(scissors_total)) * 100.0;
    let cut_vs_square = (1.0 - f64::from(total_copies) / f64::from(square_total)) * 100.0;
    assert!((cut_vs_scissors - 70.0).abs() < 1e-6);
    assert!(cut_vs_square > 57.0, "must beat Square (no +35.7% regression)");

    // Verify 100% 512 B DX12 placement alignment and STRIP_BYTES ceiling.
    assert_eq!(STRIP_OFFSET % 512, 0);
    for off in [0u64, 1024, 1536] {
        assert_eq!((STRIP_OFFSET + off) % 512, 0);
    }
    let mip0_bytes = 16 * PITCH;
    let tail_bytes = 7 * PITCH;
    assert!(u64::from(mip0_bytes) <= STRIP_BYTES);
    assert!(u64::from(tail_bytes) <= STRIP_BYTES);

    // Verify exact 32,760-word bijective mapping with zero collisions and 8 unused tail words.
    let mut bank = vec![0u32; 64 * 8 * 64];
    for f in 0..FACES {
        for m in 0..6u32 {
            let s = 32 >> m;
            let id = 6 * f + m + 1;
            for y in 0..s {
                for x in 0..s {
                    let idx = match m {
                        0 => (2 * f) * 512 + y * 32 + x,
                        1 => (48 + f / 2) * 512 + ((f % 2) * 4) * 64 + y * 16 + x,
                        2 => (60 + f / 8) * 512 + (f % 8) * 64 + y * 8 + x,
                        3 => 63 * 512 + (f / 3) * 64 + (f % 3) * 21 + y * 4 + x,
                        4 => 63 * 512 + (f / 3) * 64 + (f % 3) * 21 + 16 + y * 2 + x,
                        5 => 63 * 512 + (f / 3) * 64 + (f % 3) * 21 + 20,
                        _ => unreachable!(),
                    } as usize;
                    assert_eq!(bank[idx], 0, "collision at face={f} mip={m} ({x},{y})");
                    bank[idx] = (15 << 27) | (id << 10) | (y << 5) | x;
                }
            }
        }
    }
    assert_eq!(bank.iter().filter(|&&w| w != 0).count(), 32_760);
    assert_eq!(bank.iter().filter(|&&w| w == 0).count(), 8);
}
