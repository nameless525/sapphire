//! Standalone signed-grid GVP1 vertex pull trial. Standard input, little endian:
//! six slabs in order, shared narrow index image, then 80 opaque tail controls.
//! Source eligibility, external signatures and original tail provenance are the
//! caller's responsibility. Compare the fixed roster again before any GPU work.
//!
//! From designs/tools/transfer, with a separate Cargo target directory:
//! python3 -ISB -c 'import sys; sys.path.append(".."); import test_m7_grid_planes as g; sys.stdout.buffer.write(b"".join(g.images()) + b"".join(g.split._tail(i) for i in range(80)))' | cargo run --offline --locked --release --bin grid
//!
//! One diagnostic pipeline uses point lists and extra fixed streams solely
//! for hardware comparisons. The two G2 readers use the same shader and keys.
//! Each point displays its own vertex ordinal. Separate 256x128 viewports
//! check every LOD prefix independently, including unused cleared pixels.
//! No timing, triangle raster, material, frame or shipping-ABI inference.
#![forbid(unsafe_code)]

use m7_transfer_probe::{Gpu, extent, open_with_limits};
use std::{
    io::{self, Read},
    process::ExitCode,
};
use wgpu::{util::DeviceExt, *};

const WIDTHS: [usize; 6] = [7, 6, 1, 18, 24, 24];
const LEVELS: [usize; 3] = [32768, 16384, 4096];
const IMAGE: usize = 32768 * 8;
const PAGE: usize = 16384;
const TAIL: usize = 32768;
const NARROW: usize = 638976;
const PACKED: usize = 6 * (IMAGE + PAGE) + 80 * TAIL;
const INPUT: usize = PACKED + NARROW + 80 * TAIL;
const FORMAT: TextureFormat = TextureFormat::Rgba32Uint;
const USAGE: TextureUsages = TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::COPY_SRC);

fn bytes(words: impl IntoIterator<Item = u32>) -> Vec<u8> {
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

// Independently build the signed fixture in prefix order. x,y -> ordinal
// is also used to check all wrapped edges of the three index lists.
fn reference() -> (Vec<u8>, Vec<u8>) {
    let mut xy = [[0u16; 256]; 128];
    let mut image = Vec::new();
    for step in [8, 2, 1] {
        for (y, row) in xy.iter_mut().enumerate() {
            for x in (0..256).step_by(step) {
                if step == 2 && x % 8 == 0 || step == 1 && x % 2 == 0 {
                    continue;
                }
                row[x] = (image.len() / 8) as u16;
                let u = x * 257;
                let v = (y * 65535 + 63) / 127;
                image.extend_from_slice(&(u as u16).to_le_bytes());
                image.extend_from_slice(&(v as u16).to_le_bytes());
                image.extend_from_slice(&[255 - x as u8, 128 + y as u8, 127, 3]);
            }
        }
    }
    let mut narrow = Vec::new();
    for step in [1, 2, 8] {
        for y in 0..128 {
            for x in (0..256).step_by(step) {
                let next = (x + step) % 256;
                let top = &xy[y];
                let bottom = &xy[(y + 1) % 128];
                let [a, b, c, d] = [top[x], top[next], bottom[x], bottom[next]];
                narrow.extend([a, b, c, b, d, c].into_iter().flat_map(u16::to_le_bytes));
            }
        }
    }
    assert_eq!((image.len(), narrow.len()), (IMAGE, NARROW));
    (image, narrow)
}

fn constants(slot: u32) -> [u32; 3] {
    [slot, (37 * slot) | (0xff25 << 16), 1 | (2 << 16)]
}

fn validate(input: &[u8], image: &[u8], narrow: &[u8]) -> bool {
    if input.len() != INPUT || &input[PACKED..PACKED + NARROW] != narrow {
        return false;
    }
    let mut pos = 0;
    let mut slot = 0;
    for (slab, n) in WIDTHS.into_iter().enumerate() {
        let buf = &input[pos..pos + IMAGE + PAGE + n * TAIL];
        if &buf[..IMAGE] != image || buf[IMAGE + 256 * n..IMAGE + PAGE].iter().any(|b| *b != 0) {
            return false;
        }
        for i in 0..n {
            let c = IMAGE + i * 256;
            let [z, normal, outline] = constants(slot as u32);
            let header = bytes([
                z,
                normal,
                outline,
                0x31505647,
                slot as u32,
                slab as u32,
                i as u32,
                n as u32,
                1,
                0,
                11,
                0,
                7,
                0,
                32768,
            ]);
            let tail = IMAGE + PAGE + i * TAIL;
            let original = PACKED + NARROW + slot * TAIL;
            if buf[c..c + 60] != header
                || buf[c + 60..c + 256].iter().any(|b| *b != 0)
                || buf[tail..tail + TAIL] != input[original..original + TAIL]
            {
                return false;
            }
            slot += 1;
        }
        pos += buf.len();
    }
    pos == PACKED && slot == 80
}

fn pipeline(device: &Device) -> RenderPipeline {
    let shader = device.create_shader_module(include_wgsl!("grid.wgsl"));
    let stream = |attributes| VertexBufferLayout {
        array_stride: 8,
        step_mode: VertexStepMode::Vertex,
        attributes,
    };
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: VertexState {
            module: &shader,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(stream(&vertex_attr_array![0=>Unorm16x4])),
                Some(stream(&vertex_attr_array![1=>Snorm16x2,2=>Snorm16x2])),
                Some(stream(&vertex_attr_array![3=>Unorm16x2,4=>Unorm8x4])),
            ],
        },
        primitive: PrimitiveState {
            topology: PrimitiveTopology::PointList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(FragmentState {
            module: &shader,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[
                Some(FORMAT.into()),
                Some(FORMAT.into()),
                Some(TextureFormat::R32Uint.into()),
            ],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn create(gpu: &Gpu, data: &[u8], usage: BufferUsages) -> Buffer {
    gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: None,
        contents: data,
        usage,
    })
}

fn original(i: usize, n: usize) -> [usize; 3] {
    [i * IMAGE, (n + i) * IMAGE, 2 * n * IMAGE]
}

fn scene(first: usize, n: usize, image: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut raw = vec![0; 2 * n * IMAGE];
    let mut draws = Vec::new();
    for i in 0..n {
        let slot = (first + i) as u32;
        let [p, b, _] = original(i, n);
        let [z, norm, outline] = constants(slot);
        let shade = bytes([norm, outline]);
        for at in (0..IMAGE).step_by(8) {
            raw[p + at..p + at + 4].copy_from_slice(&image[at..at + 4]);
            raw[p + at + 4..p + at + 8].copy_from_slice(&z.to_le_bytes());
            raw[b + at..b + at + 8].copy_from_slice(&shade);
        }
        let c = IMAGE + 256 * i;
        for offsets in [original(i, n), [0x80000000 | c, c + 4, 0]] {
            draws.extend(bytes([slot, 101 + slot]));
            draws.extend(
                [slot, 2, 3, 10, 20, 30, slot, 1, 2, 3 + slot]
                    .map(|x| (x as f32).to_le_bytes())
                    .as_flattened(),
            );
            draws.extend(bytes(offsets.map(|o| o as u32)));
            draws.extend([0; 4]);
        }
    }
    raw.extend_from_slice(image);
    (raw, draws)
}

fn expected(raw: &[u8], slot: usize, offsets: [usize; 3]) -> [Vec<u8>; 2] {
    let [p, n, s] = offsets;
    let ids = bytes([slot as u32, 101 + slot as u32]);
    let mut a = vec![0; 3 * 32768 * 16];
    let mut b = a.clone();
    for (level, count) in LEVELS.into_iter().enumerate() {
        for j in 0..count {
            let out = (level * 32768 + j) * 16;
            let at = 8 * j;
            a[out..out + 8].copy_from_slice(&raw[p + at..p + at + 8]);
            a[out + 8..out + 16].copy_from_slice(&raw[n + at..n + at + 8]);
            b[out..out + 8].copy_from_slice(&raw[s + at..s + at + 8]);
            b[out + 8..out + 16].copy_from_slice(&ids);
        }
    }
    [a, b]
}

fn run(gpu: &Gpu, input: &[u8], image: &[u8]) {
    let pipeline = pipeline(&gpu.device);
    let targets = [(); 2].map(|()| gpu.texture(extent(256, 384, 1), FORMAT, 1, USAGE));
    let mismatch_tex = gpu.texture(extent(256, 384, 1), TextureFormat::R32Uint, 1, USAGE);
    let views = targets
        .each_ref()
        .map(|t| t.create_view(&Default::default()));
    let mismatch_view = mismatch_tex.create_view(&Default::default());
    let empty = [0, 1].map(|k| {
        gpu.device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(k),
            entries: &[],
        })
    });
    let mut first = 0;
    let mut start = 0;
    let mut normalized = [[[0usize; 5]; 2]; 3];
    for n in WIDTHS {
        let end = start + IMAGE + PAGE + n * TAIL;
        let (raw, bank) = scene(first, n, image);
        let old = create(gpu, &raw, BufferUsages::VERTEX | BufferUsages::STORAGE);
        let packed = create(gpu, &input[start..end], BufferUsages::STORAGE);
        let draw = create(gpu, &bank, BufferUsages::STORAGE);
        let groups = [&old, &packed].map(|geometry| {
            gpu.device.create_bind_group(&BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(2),
                entries: &[
                    BindGroupEntry {
                        binding: 0,
                        resource: draw.as_entire_binding(),
                    },
                    BindGroupEntry {
                        binding: 2,
                        resource: geometry.as_entire_binding(),
                    },
                ],
            })
        });
        for i in 0..n {
            let mut commands = gpu.device.create_command_encoder(&Default::default());
            let mut checks = Vec::new();
            let offsets = original(i, n);
            for (mode, group) in groups.iter().enumerate() {
                {
                    let mut pass = commands.begin_render_pass(&RenderPassDescriptor {
                        color_attachments: &[
                            Some(RenderPassColorAttachment {
                                view: &views[0],
                                depth_slice: None,
                                resolve_target: None,
                                ops: Operations {
                                    load: LoadOp::Clear(Color::TRANSPARENT),
                                    store: StoreOp::Store,
                                },
                            }),
                            Some(RenderPassColorAttachment {
                                view: &views[1],
                                depth_slice: None,
                                resolve_target: None,
                                ops: Operations {
                                    load: LoadOp::Clear(Color::TRANSPARENT),
                                    store: StoreOp::Store,
                                },
                            }),
                            Some(RenderPassColorAttachment {
                                view: &mismatch_view,
                                depth_slice: None,
                                resolve_target: None,
                                ops: Operations {
                                    load: LoadOp::Clear(Color::TRANSPARENT),
                                    store: StoreOp::Store,
                                },
                            }),
                        ],
                        ..Default::default()
                    });
                    pass.set_pipeline(&pipeline);
                    for (k, bind) in empty.iter().enumerate() {
                        pass.set_bind_group(k as u32, bind, &[]);
                    }
                    pass.set_bind_group(2, group, &[]);
                    for (slot, offset) in offsets.into_iter().enumerate() {
                        pass.set_vertex_buffer(
                            slot as u32,
                            old.slice(offset as u64..(offset + IMAGE) as u64),
                        );
                    }
                    let inst = (2 * i + mode) as u32;
                    for (level, count) in LEVELS.into_iter().enumerate() {
                        pass.set_viewport(0., (128 * level) as f32, 256., 128., 0., 1.);
                        // Non-indexed point draw visits each vertex once (avoids 6x duplicate point writes).
                        pass.draw(0..count as u32, inst..inst + 1);
                    }
                }
                for (tex, data) in targets.iter().zip(expected(&raw, first + i, offsets)) {
                    checks.push(gpu.readback(&mut commands, tex, 0, data));
                }
                checks.push(gpu.readback(
                    &mut commands,
                    &mismatch_tex,
                    0,
                    vec![0; 256 * 384 * 4],
                ));
            }
            gpu.compare_rows(commands, &checks, |k, y, actual, want| {
                if actual == want {
                    return;
                }
                let arm = k / 3;
                let attachment = k % 3;
                assert_eq!(
                    attachment, 2,
                    "bad raw attribute slot={} arm={} attachment={attachment} y={y}",
                    first + i,
                    arm
                );
                for (x, word_bytes) in actual.as_chunks::<4>().0.iter().enumerate() {
                    let word = u32::from_le_bytes(*word_bytes);
                    if word == 0 {
                        continue;
                    }
                    let bytes = word.to_le_bytes();
                    assert!(
                        bytes[3] == 0 && bytes[..3].iter().all(|v| *v < 32),
                        "unexpected mismatch mask slot={} arm={} x={x} y={y} mask={word:#x}",
                        first + i,
                        arm
                    );
                    for lane in 0..5 {
                        for (mode, cases) in normalized.iter_mut().enumerate() {
                            cases[arm][lane] += usize::from((bytes[mode] >> lane) & 1);
                        }
                    }
                }
            });
        }
        first += n;
        start = end;
    }
    let corners = first * LEVELS.iter().sum::<usize>();
    println!(
        "GVP1 slabs=6 slots={first} lod=3 points_per_arm={corners} corners_per_arm={corners} raw_words_per_arm={} raw_and_id_mismatches=0",
        6 * corners
    );
    for (name, cases) in ["builtin", "multiply", "exact"].into_iter().zip(normalized) {
        println!(
            "hardware_fetch_mismatch_by_attribute {name} ordinary={:?} GVP1={:?}",
            cases[0], cases[1]
        );
        assert_eq!(cases[0], cases[1]);
    }
    assert_eq!(
        normalized[1][1], [0; 5],
        "reciprocal multiply differs from hardware fetch"
    );
    println!("PASS all five hardware attribute vectors, reciprocal multiply");
}

fn main() -> ExitCode {
    let mut input = Vec::new();
    let (image, narrow) = reference();
    if io::stdin()
        .take(INPUT as u64 + 1)
        .read_to_end(&mut input)
        .is_err()
        || !validate(&input, &image, &narrow)
    {
        eprintln!(
            "Rejected GVP1 input before device access. Expected {INPUT} bytes and exact fixture."
        );
        return ExitCode::FAILURE;
    }
    // Two Rgba32Uint targets and the mismatch word need 36 bytes a sample. The
    // WebGPU default is 32, so ask for the difference.
    let gpu = match open_with_limits(
        Features::empty(),
        &[(FORMAT, USAGE), (TextureFormat::R32Uint, USAGE)],
        Limits {
            max_color_attachment_bytes_per_sample: 36,
            ..Limits::downlevel_defaults()
        },
    ) {
        Ok(gpu) => gpu,
        Err(code) => return code,
    };
    run(&gpu, &input, &image);
    ExitCode::SUCCESS
}
