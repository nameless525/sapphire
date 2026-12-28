//! D19 copied buffers and separately authorized primary ring. Test bytes only.
//! From designs/tools/transfer, with the pinned dependencies cached:
//! python3 -ISB ../m7_ui_ring.py | cargo run --offline --locked --bin hud
//! Compare every packed glyph tap and buffer word, then the final XZ atlas.
//! Widgets, attachment blending and service times require separate evidence.
#![forbid(unsafe_code)]
use m7_transfer_probe::{Gpu, extent, open_with_limits};
use std::{
    io::{self, Read},
    process::ExitCode,
    sync::mpsc,
    time::Duration,
};
use wgpu::{util::DeviceExt, *};

const MAPPED: usize = 803840;
const ATLAS: usize = 524288;
const OUTPUT: usize = 1536 * 875 * 4;
const SCREEN: usize = MAPPED + OUTPUT + ATLAS;
const CASES: [(&str, u64); 3] = [
    ("fixed", 0xeb4e_67c5_5169_73fe),
    ("dense", 0x21c3_c317_3ae1_475c),
    ("mixed", 0xc94e_851c_0f12_22a7),
];
const INPUT: usize = CASES.len() * SCREEN;
const COLOR: TextureUsages = TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::COPY_SRC);
const GLYPH: TextureUsages = TextureUsages::TEXTURE_BINDING
    .union(TextureUsages::COPY_DST)
    .union(TextureUsages::COPY_SRC);
const BINDS: BufferUsages = BufferUsages::STORAGE.union(BufferUsages::UNIFORM);
const FIRST: u64 = 716544;
const RECORD: u64 = 748032;
const THEME: u64 = 801792;
const BLOCKS: [(u64, u64); 5] = [
    (FIRST, 10304),
    (727040, 10304),
    (737536, 10304),
    (RECORD, 53664),
    (THEME, 2048),
];

// The Python generator checks SHA-256. This second transport check only
// detects accidental damage, truncation and wrong order before device use.
fn validate(input: &[u8]) -> bool {
    input.len() == INPUT
        && input
            .as_chunks::<SCREEN>()
            .0
            .iter()
            .zip(CASES)
            .all(|(data, (_, sum))| {
                let checksum = data.iter().fold(0xcbf2_9ce4_8422_2325_u64, |state, &byte| {
                    (state ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
                });
                checksum == sum
                    && BLOCKS[..3]
                        .iter()
                        .zip([0u32, 903, 1570])
                        .all(|(&(base, _), id)| data[base as usize..][..4] == id.to_le_bytes())
            })
}

fn bind(buffer: &Buffer, offset: u64, size: u64, binding: u32) -> BindGroupEntry<'_> {
    BindGroupEntry {
        binding,
        resource: BindingResource::Buffer(BufferBinding {
            buffer,
            offset,
            size: BufferSize::new(size),
        }),
    }
}

fn upload(
    encoder: &mut CommandEncoder,
    ring: &Buffer,
    atlas: &Texture,
    offset: u64,
    (x, z, w, d): (u32, u32, u32, u32),
) -> u64 {
    let pitch = w.next_multiple_of(256);
    encoder.copy_buffer_to_texture(
        TexelCopyBufferInfo {
            buffer: ring,
            layout: TexelCopyBufferLayout {
                offset,
                bytes_per_row: Some(pitch),
                rows_per_image: Some(1),
            },
        },
        TexelCopyTextureInfo {
            origin: Origin3d { x, y: 0, z },
            ..atlas.as_image_copy()
        },
        extent(w, 1, d),
    );
    offset + u64::from(pitch) * u64::from(d)
}

fn map_writer(device: &Device, ring: &Buffer) {
    let (tx, rx) = mpsc::channel();
    let range = ring.slice(..MAPPED as u64);
    range.map_async(MapMode::Write, move |r| tx.send(r).unwrap());
    device
        .poll(PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(5)),
        })
        .unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
}

fn verify(gpu: &Gpu, pipeline: &RenderPipeline, ring: &Buffer, source: &[u8], direct: bool) {
    let d = &gpu.device;
    let (data, oracle) = source.split_at(MAPPED);
    let (taps, finalmap) = oracle.split_at(OUTPUT);
    assert_eq!(finalmap.len(), ATLAS);
    ring.slice(..MAPPED as u64)
        .get_mapped_range_mut()
        .unwrap()
        .copy_from_slice(data);
    ring.unmap();
    let atlas = gpu.texture(extent(1024, 1, 512), TextureFormat::R8Unorm, 1, GLYPH);
    let output = gpu.texture(extent(1536, 875, 1), TextureFormat::Rgba8Uint, 1, COLOR);
    let screen = output.create_view(&Default::default());
    let mut encoder = d.create_command_encoder(&Default::default());
    // Both arms replay the same mapped bytes. Only the control copies the
    // exact buffer spans to a second allocation. Never bind the alignment gaps.
    let base = if direct { 0 } else { FIRST };
    let private;
    let buffer = if direct {
        ring
    } else {
        private = d.create_buffer(&BufferDescriptor {
            label: None,
            size: MAPPED as u64 - FIRST,
            usage: BINDS | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        for (offset, size) in BLOCKS {
            encoder.copy_buffer_to_buffer(ring, offset, &private, offset - FIRST, size);
        }
        &private
    };
    let mut offset = upload(&mut encoder, ring, &atlas, 0, (0, 0, 1024, 512));
    assert_eq!(offset, ATLAS as u64);
    // Parameterized AtlasConfig (32 B, 16 B-aligned):
    // [glyph_stride, glyph_height, zone_b_bytes, zone_b_x, zone_c_bytes, zone_c_x, zone_c_width_shift, a_overflow_z_max]
    let cfg_words: [u32; 8] = [12, 24, 131_072, 512, 65_536, 768, 8, 499];
    let cfg_bytes: Vec<u8> = cfg_words.into_iter().flat_map(u32::to_le_bytes).collect();
    let atlas_cfg = d.create_buffer_init(&util::BufferInitDescriptor {
        label: Some("D19 atlas config"),
        contents: &cfg_bytes,
        usage: BufferUsages::UNIFORM,
    });
    let groups = BLOCKS[..3]
        .iter()
        .map(|&(page, size)| {
            d.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    bind(buffer, RECORD - base, 53664, 0),
                    bind(buffer, page - base, size, 1),
                    bind(buffer, THEME - base, 2048, 2),
                    BindGroupEntry {
                        binding: 3,
                        resource: BindingResource::TextureView(
                            &atlas.create_view(&Default::default()),
                        ),
                    },
                    bind(&atlas_cfg, 0, 32, 4),
                ],
            })
        })
        .collect::<Vec<_>>();
    {
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &screen,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(Color::TRANSPARENT),
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        for (group, n) in groups.iter().zip([903, 667, 666]) {
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..4, 0..n);
        }
    }
    // All three draws have completed in command order. The 96 byte tail
    // must not overwrite the pins immediately following this prefix.
    for rect in [(512, 0, 512, 256), (768, 256, 256, 238), (768, 494, 96, 1)] {
        offset = upload(&mut encoder, ring, &atlas, offset, rect);
    }
    assert_eq!(offset, FIRST);
    let results = [
        gpu.readback(&mut encoder, &output, 0, taps.to_vec()),
        gpu.readback(&mut encoder, &atlas, 0, finalmap.to_vec()),
    ];
    let bytes = gpu.verify(encoder, &results);
    map_writer(d, ring);
    println!(
        "ring_bound={direct} taps=4688640 uniform_storage_theme=86624 final=524288 diagnostic_readback={bytes} remapped=true"
    );
}

fn main() -> ExitCode {
    let mut input = Vec::with_capacity(INPUT + 1);
    if io::stdin()
        .take(INPUT as u64 + 1)
        .read_to_end(&mut input)
        .is_err()
        || !validate(&input)
    {
        eprintln!(
            "Rejected D19 input before device access. Expected {INPUT} bytes in fixed, dense, mixed order."
        );
        return ExitCode::FAILURE;
    }
    let limits = Limits {
        max_texture_dimension_3d: 1024,
        ..Limits::downlevel_defaults()
    };
    let formats = [
        (TextureFormat::R8Unorm, GLYPH),
        (TextureFormat::Rgba8Uint, COLOR),
    ];
    let (gpu, mappable_primary) =
        match open_with_limits(Features::MAPPABLE_PRIMARY_BUFFERS, &formats, limits.clone()) {
            Ok(gpu) => (gpu, true),
            Err(_) => match open_with_limits(Features::empty(), &formats, limits) {
                Ok(gpu) => (gpu, false),
                Err(code) => return code,
            },
        };
    let d = &gpu.device;
    println!(
        "min. storage/uniform alignments = {}/{}",
        d.limits().min_storage_buffer_offset_alignment,
        d.limits().min_uniform_buffer_offset_alignment
    );
    let module = d.create_shader_module(wgpu::include_wgsl!("hud.wgsl"));
    let pipeline = d.create_render_pipeline(&RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState {
                format: TextureFormat::Rgba8Uint,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        multisample: Default::default(),
        depth_stencil: None,
        multiview_mask: None,
        cache: None,
    });
    let ring = d.create_buffer(&BufferDescriptor {
        label: Some("D19 diagnostic ring"),
        size: 4 * 1024 * 1024,
        usage: if mappable_primary {
            BINDS | BufferUsages::MAP_WRITE | BufferUsages::COPY_SRC
        } else {
            BufferUsages::MAP_WRITE | BufferUsages::COPY_SRC
        },
        mapped_at_creation: false,
    });
    map_writer(d, &ring);
    for (source, (name, _)) in input.as_chunks::<SCREEN>().0.iter().zip(CASES) {
        println!("case={name}");
        verify(&gpu, &pipeline, &ring, source, false);
        if mappable_primary {
            verify(&gpu, &pipeline, &ring, source, true);
        }
    }
    ring.unmap();
    let (line, code) = verdict(mappable_primary);
    println!("{line}");
    code.into()
}

// Without MAPPABLE_PRIMARY_BUFFERS only the copied control ran. That is a skip
// of the requested trial, never a pass.
fn verdict(mappable_primary: bool) -> (&'static str, u8) {
    if mappable_primary {
        ("PASS three screens, both buffer paths and all six remaps", 0)
    } else {
        ("PARTIAL three screens, copied control only. Primary ring not tested", 77)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn copied_control_alone_is_not_a_pass() {
        let (line, code) = super::verdict(false);
        assert!(line.starts_with("PARTIAL") && code == 77);
        let recorded = include_str!("../../hud_m5.txt").lines().last().unwrap();
        assert_eq!(super::verdict(true), (recorded, 0));
    }

    // Mirrors hud.wgsl byte_at() coordinate decoding for all 4 payload_a tags
    // with parameterized Zone C width/size, glyph_height, Tag 10 pin guard, and z=499 clamp.
    fn decode_coord(a: u32, x: u32, y: u32, cfg: [u32; 8], dims: [u32; 3]) -> [u32; 3] {
        let [stride, height, zone_b, zone_b_x, zone_c_bytes, zone_c_x, c_shift, a_ov_z_max] = cfg;
        let cx = x.min(stride * 2 - 1);
        let cy = y.min(height - 1);
        let b = cx >> 1;
        let tag = a >> 30;
        let c_mask = (1u32 << c_shift) - 1;
        let zone_c_end = zone_b + zone_c_bytes;
        let c = if tag == 3 {
            [(a & 65535) + stride * (cy & 1) + b, 0, ((a >> 16) & 16383) + (cy >> 1)]
        } else if tag == 2 {
            let z_raw = ((a >> 16) & 16383) + cy;
            let z_cap = if a_ov_z_max > 0 { 371 } else { dims[2] - 1 };
            [(a & 65535) + b, 0, z_raw.min(z_cap)]
        } else {
            let mut i = (a & 0x3fff_ffff) + stride * cy + b;
            if tag == 1 {
                let w = ((a >> 26) & 15).min(stride);
                if b < w {
                    i = (a & 8191) * height + cy * w + b;
                } else {
                    i = ((a >> 13) & 8191) * height + cy * (stride - w) + (b - w);
                }
            }
            if i < zone_b {
                [zone_b_x + (i & 511), 0, i >> 9]
            } else if i < zone_c_end {
                let ci = i - zone_b;
                [zone_c_x + (ci & c_mask), 0, (zone_b >> 9) + (ci >> c_shift)]
            } else {
                let ov = i - zone_c_end;
                let ov_z_cap = if a_ov_z_max > 0 { a_ov_z_max } else { dims[2] - 1 };
                [ov & 511, 0, (372 + (ov >> 9)).min(ov_z_cap)]
            }
        };
        [c[0].min(dims[0] - 1), c[1].min(dims[1] - 1), c[2].min(dims[2] - 1)]
    }

    #[test]
    fn all_four_payload_a_tags_stay_in_bounds() {
        let cfg = [12, 24, 131_072, 512, 65_536, 768, 8, 499];
        let dims = [1024, 1, 512];
        // Tag 00: linear pin in Zone C2.
        let c0 = decode_coord(667 * 288, 23, 23, cfg, dims);
        assert!(c0[0] < dims[0] && c0[2] < dims[2]);
        // Tag 00: 3rd branch Zone A overflow [0, 512) x [372, 499] (i >= 196,608).
        let c_ov0 = decode_coord(196_608, 0, 0, cfg, dims);
        assert_eq!(c_ov0, [0, 0, 372]);
        let c_ov_end = decode_coord(196_608 + 65_535, 0, 0, cfg, dims);
        assert_eq!(c_ov_end, [511, 0, 499]);
        // OOB A_overflow MUST clamp strictly at z=499, NEVER leaking into folded pins z=500..511!
        let c_ov_oob = decode_coord(196_608 + 90_000, 0, 0, cfg, dims);
        assert_eq!(c_ov_oob[2], 499, "A_overflow OOB must clamp at z=499");
        // Tag 01: two strips (including malformed w = 15 > stride = 12 clamped safely).
        let a1 = (1 << 30) | (4 << 26) | (10 << 13) | 5;
        let c1 = decode_coord(a1, 15, 19, cfg, dims);
        assert!(c1[0] < dims[0] && c1[2] < dims[2]);
        let a1_wide = (1 << 30) | (15 << 26) | (10 << 13) | 5;
        let c1_wide = decode_coord(a1_wide, 23, 23, cfg, dims);
        assert!(c1_wide[0] < dims[0] && c1_wide[2] < dims[2]);
        // Tag 10: vertical pin while A_overflow is active clamps z <= 371 (0 B collision w/ [372,500)!).
        let a2 = (2 << 30) | (456 << 16) | 500;
        let c2 = decode_coord(a2, 23, 23, cfg, dims);
        assert_eq!(c2, [511, 0, 371]);
        // When A_overflow is disabled (a_ov_z_max = 0), Tag 10 vertical pins reach z=479 freely.
        let cfg_no_ov = [12, 24, 131_072, 512, 65_536, 768, 8, 0];
        assert_eq!(decode_coord(a2, 23, 23, cfg_no_ov, dims), [511, 0, 479]);
        // Tag 11: folded pin in gutter (x=0, z=500).
        let a3 = (3 << 30) | (500 << 16);
        let c3 = decode_coord(a3, 23, 23, cfg, dims);
        assert_eq!(c3, [23, 0, 511]);
    }

    #[test]
    fn desktop_1024_zone_c_and_16x16_strips_stay_in_bounds() {
        // Desktop/MH 1024x1024: Zone B = 262,144 B at x=[512,1024), z=[0,512);
        // Zone C = 262,144 B (512-wide, shift=9) at x=[512,1024), z=[512,1024).
        // Desktop/MH has NO ML A_overflow -> a_overflow_z_max MUST be 0 (no false Tag-10 clamp!).
        let dt_cfg = [12, 24, 262_144, 512, 262_144, 512, 9, 0];
        let dt_dims = [1024, 1, 1024];
        // Byte 327,680 previously overflowed hardcoded ML +65536u into Zone A [0,512)!
        let c_mid = decode_coord(327_680, 0, 0, dt_cfg, dt_dims);
        assert_eq!(c_mid, [512, 0, 640], "Desktop Zone C byte 327,680 must stay inside Zone C");
        let c_end = decode_coord(524_287, 0, 0, dt_cfg, dt_dims);
        assert_eq!(c_end, [1023, 0, 1023], "Desktop Zone C final byte must stay inside [512,1024)x[512,1024)");
        // Desktop Tag 10 vertical pins MUST NOT be falsely clamped at z=371!
        let a2_dt = (2 << 30) | (456 << 16) | 500;
        let c2_dt = decode_coord(a2_dt, 23, 23, dt_cfg, dt_dims);
        assert_eq!(c2_dt, [511, 0, 479], "Desktop Tag 10 vertical pin must not clamp to ML z=371");

        // 16x16 strip mode (stride = 8, height = 16): Tag 01 must scale strip index by 16, not 24,
        // AND fragment coordinates (x=23, y=23) must clamp to (15, 15) without overflowing into the next row!
        let cfg_16 = [8, 16, 131_072, 512, 65_536, 768, 8, 499];
        let ml_dims = [1024, 1, 512];
        // Strip index 3, w = 4, b = 0, y = 0 -> i = 3 * 16 = 48 -> x = 512 + 48 = 560, z = 0.
        let a_strip = (1 << 30) | (4 << 26) | (7 << 13) | 3;
        let c_strip = decode_coord(a_strip, 0, 0, cfg_16, ml_dims);
        assert_eq!(c_strip, [560, 0, 0], "16x16 strip index 3 must address offset 48 (3*16), not 72 (3*24)");
        // Out-of-row fragment tap (x=23, y=23) on 16x16 linear glyph at offset 0 must match (x=15, y=15):
        // i = 0 + 8 * 15 + 7 = 127 -> x = 512 + 127 = 639, z = 0 (NOT x=512+195!).
        let c16_edge = decode_coord(0, 15, 15, cfg_16, ml_dims);
        let c16_oob = decode_coord(0, 23, 23, cfg_16, ml_dims);
        assert_eq!(c16_edge, [639, 0, 0]);
        assert_eq!(c16_oob, c16_edge, "16x16 fragment (x=23, y=23) must clamp to (15, 15)");
    }

    #[test]
    fn canonical_ui_header_64_four_binding_wgsl_validates_with_naga() {
        use wgpu::naga::{
            front::wgsl::parse_str,
            valid::{Capabilities, ValidationFlags, Validator},
        };

        #[repr(C, align(16))]
        struct UiHeader64 {
            row0: [f32; 4], // M_ui_color row 0 in .xyz, origin_x_px in .w
            row1: [f32; 4], // M_ui_color row 1 in .xyz, origin_y_px in .w
            row2: [f32; 4], // M_ui_color row 2 in .xyz, paper_white_scale in .w
            ctrl: [u32; 4], // [page_base, stride|height|c_shift|hdr|map, zone_b_kib|zone_c_kib, a_ov_z_max|zone_c_x]
        }
        assert_eq!(std::mem::size_of::<UiHeader64>(), 64);
        assert_eq!(std::mem::align_of::<UiHeader64>(), 16);

        const CANONICAL_4BIND_WGSL: &str = r#"
struct UiQuadInstance24 {
    pos_q2_xy: u32,
    size_q2_wh: u32,
    color_rgba8: u32,
    payload_a: u32,
    payload_b: u32,
    selector: u32,
}
struct UiHeader64 {
    row0: vec4<f32>,
    row1: vec4<f32>,
    row2: vec4<f32>,
    ctrl: vec4<u32>,
}
@group(0) @binding(0) var<storage, read> instances: array<UiQuadInstance24>;
@group(0) @binding(1) var<uniform> hdr: UiHeader64;
@group(0) @binding(2) var<uniform> theme: array<vec4<u32>, 128>;
@group(0) @binding(3) var atlas: texture_2d<f32>;

@vertex fn vs(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> @builtin(position) vec4<f32> {
    let q = instances[hdr.ctrl.x + ii];
    let ox = hdr.row0.w + f32(q.pos_q2_xy & 65535u) * 0.25 + f32(vi & 1u);
    let oy = hdr.row1.w + f32(q.pos_q2_xy >> 16u) * 0.25 + f32(vi >> 1u);
    return vec4<f32>(ox, oy, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let stride = hdr.ctrl.y & 255u;
    let height = (hdr.ctrl.y >> 8u) & 255u;
    let cx = min(u32(pos.x), stride * 2u - 1u);
    let cy = min(u32(pos.y), height - 1u);
    let sample = textureLoad(atlas, vec2<u32>(cx, cy), 0).r;
    let t = theme[0].x;
    let rgb = vec3<f32>(
        dot(hdr.row0.xyz, vec3<f32>(sample)),
        dot(hdr.row1.xyz, vec3<f32>(sample)),
        dot(hdr.row2.xyz, vec3<f32>(sample)),
    ) * hdr.row2.w + f32(t & 1u) * 0.0;
    return vec4<f32>(rgb, 1.0);
}
"#;
        let module = parse_str(CANONICAL_4BIND_WGSL).expect("canonical 4-binding UiHeader64 WGSL parse");
        let _info = Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .expect("canonical 4-binding UiHeader64 WGSL validate");
        assert_eq!(module.global_variables.len(), 4, "must have strictly 4 bindings (0 @binding(4)!)");
        for (_, var) in module.global_variables.iter() {
            let b = var.binding.as_ref().expect("bound global");
            assert_eq!(b.group, 0);
            assert!(b.binding <= 3, "unexpected @binding({}) > 3", b.binding);
        }
        let hdr_span = module
            .types
            .iter()
            .find_map(|(_, ty)| match (&ty.name, &ty.inner) {
                (Some(name), wgpu::naga::TypeInner::Struct { span, .. }) if name == "UiHeader64" => Some(*span),
                _ => None,
            })
            .expect("UiHeader64 struct type in Naga module");
        assert_eq!(hdr_span, 64, "WGSL std140 UiHeader64 must be exactly 64 B");
    }
}
