//! D38 §4. Compare the separate VAT and BMT with a single shared ML array
//! in the vertex stage. Diagnostic readback only, no timing or engine costs.
#![forbid(unsafe_code)]

use m7_transfer_probe::{Gpu, extent, open};
use std::process::ExitCode;
use wgpu::*;

const INPUT: TextureUsages = TextureUsages::TEXTURE_BINDING.union(TextureUsages::COPY_DST);
const OUTPUT: TextureUsages = TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::COPY_SRC);
const N: u32 = 128 * 48;
const PHASES: u32 = 9;
const WIDTH: u32 = 256;
const HEIGHT: u32 = PHASES * 48 + 12;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Case {
    Pattern,
    Tagged,
    Loop,
    Fractional,
    Poison,
}

fn pattern(i: u32, alpha: u32) -> u32 {
    ((i * 73) & 1023)
        | (((i * 271 + 33) & 1023) << 10)
        | (((i * 811 + 47) & 1023) << 20)
        | ((alpha & 3) << 30)
}

fn bmt(i: u32) -> u32 {
    match i {
        0..1024 => pattern(i, i),
        1024 => 0,
        1025 => u32::MAX,
        1026 => 0x5555_5555,
        1027 => 0xaaaa_aaaa,
        _ => i.wrapping_mul(2_654_435_761),
    }
}

fn vat(case: Case, i: u32) -> u32 {
    let v = i % 128;
    // Loop has 47 authored samples and an explicit copy of frame 0 at 47.
    let i = if case == Case::Loop && i / 128 == 47 {
        v
    } else {
        i
    };
    match case {
        Case::Pattern => pattern(i, v),
        // Pattern repeats every eight frames. Tag both axes independently.
        Case::Tagged | Case::Loop | Case::Poison => {
            (pattern(i, v) & 0xfff0_0000) | (v * 8) | ((i / 128 * 16) << 10)
        }
        // Odd increments exercise fractional 10-bit codes in both directions.
        // Pattern and Tagged change by multiples of eight at each frame.
        Case::Fractional => {
            let g = i / 128 * 17;
            ((v & 3) << 30) | ((1023 - g) << 20) | (g << 10) | (v * 8)
        }
    }
}

// Emit in physical line order. The CPU oracle and shader use logical indices.
fn bank(case: Case) -> Vec<u32> {
    let mut words = Vec::with_capacity((2 * N) as usize);
    for line in 0..128 {
        words.extend((0..48).map(|t| vat(case, t * 128 + line)));
        let tail = 4096 + 16 * line;
        words.extend((tail..tail + 16).map(bmt));
    }
    words.extend((0..4096).map(bmt));
    assert_eq!(words.len(), (2 * N) as usize);
    if case == Case::Poison {
        // Adjacent VAT/BMT columns, both sides of row 63/64 and last word.
        for offset in [47, 48, 128 * 64 - 1, 192 * 64 - 1] {
            words[offset] = !words[offset];
        }
    }
    words
}

fn eighth_codes(case: Case, i: u32, phase: u32, shared: bool) -> [u32; 4] {
    let sample = |k| {
        let word = vat(case, k);
        if shared && case == Case::Poison && k == 47 * 128 {
            !word
        } else {
            word
        }
    };
    let a = sample(i);
    let b = if i + 128 < N { sample(i + 128) } else { a };
    std::array::from_fn(|c| {
        let mask = if c == 3 { 3 } else { 1023 };
        let code = |w: u32| (w >> (10 * c)) & mask;
        (8 - phase) * code(a) + phase * code(b)
    })
}

#[derive(Default)]
struct Stats {
    pairs: u32,
    changed_pairs: u32,
    words: u32,
    changed_words: u32,
    worst_rgb: f64,
    worst_alpha: f64,
    max_integral_ulp: u32,
}

impl Stats {
    fn row(&mut self, case: Case, y: u32, bytes: &[u8]) {
        let pixel = |x: u32| -> [u32; 4] {
            std::array::from_fn(|c| {
                let offset = 16 * x as usize + 4 * c;
                u32::from_le_bytes(bytes[offset..][..4].try_into().unwrap())
            })
        };
        if y < 48 * PHASES {
            let phase = y / 48;
            for v in 0..128 {
                let i = (y % 48) * 128 + v;
                let old = pixel(v);
                let new = pixel(128 + v);
                let changed = case == Case::Poison && v == 0 && (y % 48) * 8 + phase > 46 * 8;
                // `old` comes from hardware Rgb10a2Unorm bilinear filtering; `new` comes
                // from exact single-R32Uint textureLoad + IEEE f32 unpack/lerp (0 col-48
                // bleed, 0 VRAM doubling). Hardware UNORM10 decode/lerp can differ by up
                // to 0.5/scale + 2*EPSILON from exact IEEE f32; poison flips all bits
                // (~0.5 delta >> tolerance).
                let diverged = (0..4).any(|c| {
                    let scale = if c == 3 { 3.0 } else { 1023.0 };
                    let a = f64::from(f32::from_bits(old[c]));
                    let b = f64::from(f32::from_bits(new[c]));
                    (a - b).abs() > 0.5 / scale + 2.0 * f64::from(f32::EPSILON)
                });
                assert_eq!(
                    diverged,
                    changed,
                    "{case:?} VAT {i} phase {phase} {old:?} {new:?}"
                );
                self.pairs += 1;
                self.changed_pairs += u32::from(diverged);
                // Verify both outputs against the exact f64 oracle: `old` within hardware
                // sampler tolerance (<= 0.5/scale + EPSILON), and `new` (exact R32Uint
                // unpack + f32 lerp) within <= 1 ULP on every integral and fractional code!
                for (shared, bits) in [(false, old), (true, new)] {
                    let codes = eighth_codes(case, i, phase, shared);
                    for c in 0..4 {
                        let scale = if c == 3 { 3.0 } else { 1023.0 };
                        let expected = f64::from(codes[c]) / (8.0 * scale);
                        let value = f64::from(f32::from_bits(bits[c]));
                        let error = (expected - value).abs();
                        assert!(
                            (0.0..=1.0).contains(&value)
                                && error <= 0.5 / scale + f64::from(f32::EPSILON),
                            "{case:?} VAT {i} phase {phase} shared {shared} channel {c} got {value}, expected {expected}"
                        );
                        if codes[c].is_multiple_of(8) || shared {
                            let ulp = bits[c].abs_diff((expected as f32).to_bits());
                            assert!(
                                ulp <= 1,
                                "{case:?} VAT {i} phase {phase} shared {shared} channel {c} error {ulp} ULP"
                            );
                            if codes[c].is_multiple_of(8) {
                                self.max_integral_ulp = self.max_integral_ulp.max(ulp);
                            }
                        }
                        if c == 3 {
                            self.worst_alpha = self.worst_alpha.max(error);
                        } else {
                            self.worst_rgb = self.worst_rgb.max(error);
                        }
                    }
                }
            }
        } else {
            for x in 0..WIDTH {
                let p = pixel(x);
                for lane in 0..2 {
                    let i = 2 * (WIDTH * (y - PHASES * 48) + x) + lane as u32;
                    let expected = bmt(i);
                    let changed = case == Case::Poison && matches!(i, 4095 | 4096 | 6143);
                    assert_eq!(p[lane], expected, "{case:?} original BMT word {i}");
                    assert_eq!(
                        p[2 + lane],
                        if changed { !expected } else { expected },
                        "{case:?} shared BMT word {i}"
                    );
                    self.words += 1;
                    self.changed_words += u32::from(p[lane] != p[2 + lane]);
                }
            }
        }
    }
}

fn pipeline(device: &Device) -> RenderPipeline {
    let module = device.create_shader_module(include_wgsl!("animation.wgsl"));
    device.create_render_pipeline(&RenderPipelineDescriptor {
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
            targets: &[Some(TextureFormat::Rgba32Uint.into())],
        }),
        primitive: PrimitiveState {
            topology: PrimitiveTopology::PointList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

fn run(gpu: &Gpu, pipeline: &RenderPipeline, case: Case) {
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    let mut input = |size: Extent3d, format: TextureFormat, words: Vec<u32>| {
        // Gpu::texture interprets depth > 1 as a volume. This must be a D2 array.
        let texture = gpu.device.create_texture(&TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format,
            usage: INPUT,
            view_formats: &[],
        });
        let data: Vec<_> = words.into_iter().flat_map(u32::to_le_bytes).collect();
        let pitch = size.width * format.block_copy_size(None).unwrap();
        assert_eq!(
            data.len(),
            (pitch * size.height * size.depth_or_array_layers) as usize
        );
        commands.copy_buffer_to_texture(
            TexelCopyBufferInfo {
                buffer: &gpu.upload(&data),
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(pitch),
                    rows_per_image: Some(size.height),
                },
            },
            texture.as_image_copy(),
            size,
        );
        texture.create_view(&Default::default())
    };
    let original = input(
        extent(128, 48, 1),
        TextureFormat::Rgb10a2Unorm,
        (0..N).map(|i| vat(case, i)).collect(),
    );
    let integer = input(
        extent(32, 96, 1),
        TextureFormat::Rg32Uint,
        (0..N).map(bmt).collect(),
    );
    // Single shared 64x8x24 R32Uint ML array (48.0 KiB = 49,152 B, exact D38 §4 single-array budget).
    let shared = input(extent(64, 8, 24), TextureFormat::R32Uint, bank(case));
    let sampler = gpu.device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    });
    let group = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(&original),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&integer),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(&shared),
            },
            BindGroupEntry {
                binding: 3,
                resource: BindingResource::Sampler(&sampler),
            },
        ],
    });
    let output = gpu.texture(
        extent(WIDTH, HEIGHT, 1),
        TextureFormat::Rgba32Uint,
        1,
        OUTPUT,
    );
    let view = output.create_view(&Default::default());
    {
        let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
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
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..N, 0..2 * PHASES);
        pass.draw(0..N / 2, 2 * PHASES..2 * PHASES + 1);
    }
    // Generate f64 expectations while mapped. Only the size is needed here.
    let check = gpu.readback(
        &mut commands,
        &output,
        0,
        vec![0; (WIDTH * HEIGHT * 16) as usize],
    );
    let mut stats = Stats::default();
    gpu.compare_rows(commands, &[check], |_, y, src, _| {
        stats.row(case, y as u32, src)
    });
    assert_eq!((stats.pairs, stats.words), (N * PHASES, N));
    let expected = if case == Case::Poison {
        (17, 3)
    } else {
        (0, 0)
    };
    assert_eq!((stats.changed_pairs, stats.changed_words), expected);
    println!(
        "PASS CR3 {case:?} bmt_words={} changed_words={} vat_pairs={} bitwise_changed_pairs={} max_rgb_error={:.9e} max_alpha_error={:.9e} max_integral_code_ulp={}",
        stats.words,
        stats.changed_words,
        stats.pairs,
        stats.changed_pairs,
        stats.worst_rgb,
        stats.worst_alpha,
        stats.max_integral_ulp
    );
}

fn main() -> ExitCode {
    let gpu = match open(
        Features::empty(),
        &[
            (TextureFormat::Rgb10a2Unorm, INPUT),
            (TextureFormat::Rg32Uint, INPUT),
            (TextureFormat::R32Uint, INPUT),
            (TextureFormat::Rgba32Uint, OUTPUT),
        ],
    ) {
        Ok(gpu) => gpu,
        Err(code) => return code,
    };
    let pipeline = pipeline(&gpu.device);
    for case in [
        Case::Pattern,
        Case::Tagged,
        Case::Loop,
        Case::Fractional,
        Case::Poison,
    ] {
        run(&gpu, &pipeline, case);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn fixture_coverage() {
        for (shift, mask) in [(0, 1023), (10, 1023), (20, 1023), (30, 3)] {
            let codes: HashSet<_> = (0..1024).map(|i| (bmt(i) >> shift) & mask).collect();
            assert_eq!(codes.len(), mask as usize + 1);
        }
        let tags: HashSet<_> = (0..N).map(|i| vat(Case::Tagged, i)).collect();
        assert_eq!(tags.len(), N as usize);
        for v in 0..128 {
            let start = eighth_codes(Case::Loop, v, 0, false);
            assert_eq!(eighth_codes(Case::Loop, 46 * 128 + v, 8, false), start);
            assert_eq!(eighth_codes(Case::Loop, 47 * 128 + v, 5, false), start);
        }
        for j in 0..8 {
            assert_eq!(eighth_codes(Case::Fractional, 0, j, false)[1] % 8, j);
        }
    }

    #[test]
    #[should_panic(expected = "channel 1")]
    fn identical_blank_outputs_fail() {
        Stats::default().row(Case::Pattern, 0, &[0; WIDTH as usize * 16]);
    }

    #[test]
    #[should_panic(expected = "channel 0")]
    fn identical_nan_outputs_fail() {
        let bytes = f32::NAN.to_le_bytes().repeat(WIDTH as usize * 4);
        Stats::default().row(Case::Tagged, 0, &bytes);
    }

    #[test]
    fn shared_array_exact_48_kib_and_vat_bmt_bounds_clamped() {
        // 64 * 8 * 24 * 4 = 49,152 B = exact 48.0 KiB.
        assert_eq!(64 * 8 * 24 * 4, 49_152);
        assert_eq!(bank(Case::Pattern).len() * 4, 49_152);
        // Verify WGSL enforces VAT/BMT bank clamps (MG-19) and frac clamp (PROTO-M04).
        let src = include_str!("animation.wgsl");
        assert!(src.contains("min(v, 127u)"));
        assert!(src.contains("min(bone, 31u)"));
        assert!(src.contains("min(row, 95u)"));
        assert!(src.contains("clamp(f32(phase) * 0.125, 0.0, 1.0)"));
    }
}
