//! D17 single-row integer attachment → transfer → three post uniform words.
#![forbid(unsafe_code)]

use m7_transfer_probe::{Gpu, extent, open};
use std::process::ExitCode;
use wgpu::*;

const FORMAT: TextureFormat = TextureFormat::Rgba32Uint;
const USAGE: TextureUsages = TextureUsages::RENDER_ATTACHMENT
    .union(TextureUsages::COPY_SRC)
    .union(TextureUsages::TEXTURE_BINDING);
const PITCH: u32 = COPY_BYTES_PER_ROW_ALIGNMENT;
// a73ae4f shaders/post.wgsl PostUniforms, expressed in vec4 rows.
const POST_ROWS: u32 = 12 + 4 * 5 + 8 * 3 + 21 + 2 + 2 + 2;
const PATCHES: [(u64, u64); 3] = [(48, 0), (32, 172), (36, 1324)];
const CASES: [(usize, usize); 2] = [(0, 64), (256, 512)];

/// Active un-letterboxed viewport rect (MG-10): excludes cinema letterbox / pillarbox
/// black bars from auto-exposure metering so black bars cannot bias metering by -16 EV.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ViewportRect {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

impl ViewportRect {
    fn active_unletterboxed(fb_w: u32, fb_h: u32, content_aspect: f32) -> Self {
        if fb_w == 0 || fb_h == 0 || !(content_aspect > 0.0) {
            return Self {
                x0: 0,
                y0: 0,
                x1: fb_w,
                y1: fb_h,
            };
        }
        let fb_aspect = fb_w as f32 / fb_h as f32;
        if content_aspect > fb_aspect {
            let active_h = ((fb_w as f32 / content_aspect).round() as u32).clamp(1, fb_h);
            let pad = (fb_h - active_h) / 2;
            Self {
                x0: 0,
                y0: pad,
                x1: fb_w,
                y1: pad + active_h,
            }
        } else {
            let active_w = ((fb_h as f32 * content_aspect).round() as u32).clamp(1, fb_w);
            let pad = (fb_w - active_w) / 2;
            Self {
                x0: pad,
                y0: 0,
                x1: pad + active_w,
                y1: fb_h,
            }
        }
    }

    fn contains(self, x: u32, y: u32) -> bool {
        x >= self.x0 && x < self.x1 && y >= self.y0 && y < self.y1
    }
}

fn meter_active_log_luma(fb_w: u32, fb_h: u32, luma: &[f32], active: ViewportRect) -> f32 {
    let mut sum = 0.0f64;
    let mut count = 0u64;
    for y in active.y0.min(fb_h)..active.y1.min(fb_h) {
        for x in active.x0.min(fb_w)..active.x1.min(fb_w) {
            if active.contains(x, y) {
                let v = luma[(y * fb_w + x) as usize];
                if v.is_finite() {
                    sum += f64::from(v.max(1e-6).log2());
                    count += 1;
                }
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        (sum / count as f64) as f32
    }
}

fn draw(
    commands: &mut CommandEncoder,
    pipeline: &RenderPipeline,
    output: &Texture,
    group: Option<&BindGroup>,
) {
    let view = output.create_view(&Default::default());
    let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
        color_attachments: &[Some(RenderPassColorAttachment {
            view: &view,
            resolve_target: None,
            depth_slice: None,
            ops: Operations {
                load: LoadOp::Clear(Color::WHITE),
                store: StoreOp::Store,
            },
        })],
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    if let Some(group) = group {
        pass.set_bind_group(0, group, &[]);
    }
    pass.draw(0..3, 0..1);
}

fn check(gpu: &Gpu, seed: &RenderPipeline, inspect: &RenderPipeline, base: usize, span: usize) {
    let state = gpu.texture(extent(4, 1, 1), FORMAT, 1, USAGE);
    let observed = gpu.texture(extent(POST_ROWS, 1, 1), FORMAT, 1, USAGE);
    let upload = |bytes: &[u8], usage| {
        let buffer = gpu.device.create_buffer(&BufferDescriptor {
            label: None,
            size: bytes.len() as u64,
            usage: BufferUsages::COPY_DST | usage,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(&buffer, 0, bytes);
        buffer
    };
    let mut scratch = vec![0xcd; span];
    let transfer = upload(&scratch, BufferUsages::COPY_SRC);
    let mut defaults: Vec<u8> = (0..POST_ROWS * 4)
        .flat_map(|i| (0xa5a5_0000 | i).to_le_bytes())
        .collect();
    let post = upload(&defaults, BufferUsages::UNIFORM);
    let group = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &inspect.get_bind_group_layout(0),
        entries: &[BindGroupEntry {
            binding: 0,
            resource: post.as_entire_binding(),
        }],
    });

    let mut commands = gpu.device.create_command_encoder(&Default::default());
    draw(&mut commands, seed, &state, None);
    commands.copy_texture_to_buffer(
        state.as_image_copy(),
        TexelCopyBufferInfo {
            buffer: &transfer,
            layout: TexelCopyBufferLayout {
                offset: base as u64,
                bytes_per_row: Some(PITCH),
                rows_per_image: None,
            },
        },
        state.size(),
    );
    for (src, dst) in PATCHES {
        commands.copy_buffer_to_buffer(&transfer, base as u64 + src, &post, dst, 4);
    }
    draw(&mut commands, inspect, &observed, Some(&group));

    // Independent CPU expectations. Do not derive them from the patch list.
    let words = [
        (-0.25f32).to_bits(),
        1.25f32.to_bits(),
        0.125f32.to_bits(),
        19,
        3,
        2,
        1,
        0,
        0.75f32.to_bits(),
        0.375f32.to_bits(),
        0.5f32.to_bits(),
        0.625f32.to_bits(),
        1.5f32.to_bits(),
        0,
        0,
        0,
    ];
    scratch[base..base + 64].copy_from_slice(words.map(u32::to_le_bytes).as_flattened());
    let (rows, _) = defaults.as_chunks_mut::<16>();
    rows[0][..4].copy_from_slice(&1.5f32.to_le_bytes()); // composite.x
    rows[10][12..].copy_from_slice(&0.75f32.to_le_bytes()); // flare.w
    rows.last_mut().unwrap()[12..].copy_from_slice(&0.375f32.to_le_bytes()); // flare_moon_light.w
    let checks = [
        gpu.read_buffer(&mut commands, &transfer, scratch),
        gpu.readback(&mut commands, &observed, 0, defaults),
    ];
    let checked = gpu.verify(commands, &checks);
    println!(
        "PASS D17 pitch={PITCH} base={base} transfer={span} occupied=64 patches=3 post={} checked={checked} mismatches=0",
        POST_ROWS * 16
    );
}

/// Verify MG-10 active un-letterboxed metering excludes letterbox/pillarbox black bars
/// without adding extra stdout lines to the frozen material_m5 transfer trace.
fn verify_mg10_letterbox_metering() {
    // 2.39:1 cinema letterbox inside 16:9 framebuffer: excludes top/bottom black bars.
    let (w, h) = (160u32, 90u32);
    let rect = ViewportRect::active_unletterboxed(w, h, 2.39);
    assert!(rect.y0 > 0 && rect.y1 < h && rect.x0 == 0 && rect.x1 == w);
    let mut luma = vec![0.0f32; (w * h) as usize];
    for y in rect.y0..rect.y1 {
        for x in rect.x0..rect.x1 {
            luma[(y * w + x) as usize] = 0.5;
        }
    }
    let active_ev = meter_active_log_luma(w, h, &luma, rect);
    let full_ev = meter_active_log_luma(
        w,
        h,
        &luma,
        ViewportRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        },
    );
    assert!((active_ev - (-1.0)).abs() < 1e-5);
    assert!(
        full_ev < -4.0,
        "unfiltered letterbox must show severe negative bias"
    );

    // 4:3 pillarbox inside 16:9 framebuffer: excludes left/right black bars.
    let p_rect = ViewportRect::active_unletterboxed(w, h, 4.0 / 3.0);
    assert!(p_rect.x0 > 0 && p_rect.x1 < w && p_rect.y0 == 0 && p_rect.y1 == h);
    let mut p_luma = vec![0.0f32; (w * h) as usize];
    for y in p_rect.y0..p_rect.y1 {
        for x in p_rect.x0..p_rect.x1 {
            p_luma[(y * w + x) as usize] = 0.25;
        }
    }
    let p_active_ev = meter_active_log_luma(w, h, &p_luma, p_rect);
    let p_full_ev = meter_active_log_luma(
        w,
        h,
        &p_luma,
        ViewportRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        },
    );
    assert!((p_active_ev - (-2.0)).abs() < 1e-5);
    assert!(p_full_ev < -4.0);

    // Degenerate zero/non-positive aspect falls back cleanly to full framebuffer rect.
    assert_eq!(
        ViewportRect::active_unletterboxed(w, h, 0.0),
        ViewportRect {
            x0: 0,
            y0: 0,
            x1: w,
            y1: h,
        }
    );
}

fn main() -> ExitCode {
    verify_mg10_letterbox_metering();
    let gpu = match open(Features::empty(), &[(FORMAT, USAGE)]) {
        Ok(gpu) => gpu,
        Err(skip) => return skip,
    };
    let module = gpu
        .device
        .create_shader_module(include_wgsl!("material.wgsl"));
    let [seed, inspect] = ["seed", "inspect"].map(|entry| {
        gpu.device
            .create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
    });
    for (base, span) in CASES {
        check(&gpu, &seed, &inspect, base, span);
    }
    ExitCode::SUCCESS
}

#[test]
fn captured_state_and_post_ranges() {
    // State texel/lane and post vec4/lane, in exposure, sun and moon order.
    let fields = [(3, 0, 0, 0), (2, 0, 10, 3), (2, 1, 82, 3)];
    assert_eq!(
        PATCHES,
        fields.map(|(x, c, row, lane)| (16 * x + 4 * c, 16 * row + 4 * lane))
    );
    let occupied = 4 * FORMAT.block_copy_size(None).unwrap() as usize;
    let post = POST_ROWS as usize * 16;
    let mut log = include_str!("../../material_m5.txt").lines();
    assert_eq!(
        log.next(),
        Some("adapter=Apple M5 backend=Metal wgpu=30.0.2")
    );
    for (base, span) in CASES {
        assert_eq!(base % 256, 0);
        assert!(base + occupied <= span);
        let line = format!(
            "PASS D17 pitch={PITCH} base={base} transfer={span} occupied={occupied} patches={} post={post} checked={} mismatches=0",
            PATCHES.len(),
            span + post
        );
        assert_eq!(log.next(), Some(line.as_str()));
    }
    assert!(log.next().is_none());
    // PROTO-M14: verify material.wgsl array length and bounds clamps match POST_ROWS.
    let wgsl = include_str!("material.wgsl");
    assert!(wgsl.contains(&format!("array<vec4u, {POST_ROWS}>")));
    assert!(wgsl.contains("min(u32(p.x), 3u)"));
    assert!(wgsl.contains(&format!("min(u32(p.x), {}u)", POST_ROWS - 1)));
    // MG-10: verify active un-letterboxed viewport excludes 2.39:1 & 4:3 black bars from metering.
    verify_mg10_letterbox_metering();
}
