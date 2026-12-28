//! D19 diagnostic: exercise the ML page geometry on one physical Metal device.
//! Counts are for atlas uploads only. No timers, engine, or external input.
#![forbid(unsafe_code)]

#[path = "glyphs/filter.rs"]
mod filter;

use m7_transfer_probe::{Gpu, extent, open_with_limits};
use std::process::ExitCode;
use wgpu::{util::DeviceExt, *};

const ATLAS: TextureUsages = TextureUsages::TEXTURE_BINDING.union(TextureUsages::COPY_DST);
const OUTPUT: TextureUsages = TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::COPY_SRC);
const AW: usize = 1024;
const AH: usize = 512;
const W: usize = 1792;
const H: usize = 528;
const SLOT: usize = 288;
const STREAM: usize = 667;
const LINEAR: usize = STREAM + 15;
const RESIDENT: usize = LINEAR + 20;
const B: usize = 512 * 256;
const BOOK: usize = 256 * 256;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Vertical,
    Folded,
    Coalesced,
    Warm,
    Fresh,
}
const CASES: [Case; 5] = [
    Case::Vertical,
    Case::Folded,
    Case::Coalesced,
    Case::Warm,
    Case::Fresh,
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Plane {
    Xy,
    Xz,
}

impl Plane {
    fn size(self, width: u32, rows: u32) -> Extent3d {
        match self {
            Self::Xy => extent(width, rows, 1),
            Self::Xz => extent(width, 1, rows),
        }
    }

    // Specialize the atlas declaration and coordinates before compilation.
    // Neither pipeline binds a dummy for the other dimension.
    fn shader(self) -> String {
        let (ty, texel, uv) = match self {
            Self::Xy => ("texture_2d", "xy", "uv"),
            Self::Xz => (
                "texture_3d",
                "vec3u(xy.x, 0, xy.y)",
                "vec3f(uv.x, 0.5, uv.y)",
            ),
        };
        include_str!("glyphs.wgsl")
            .replace("ATLAS_TYPE", ty)
            .replace("ATLAS_TEXEL", texel)
            .replace("ATLAS_UV", uv)
    }
}

fn mask(n: usize) -> [u8; SLOT] {
    let mut seed = (n as u64 + 1) * 151;
    std::array::from_fn(|_| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 56) as u8
    })
}

#[derive(Clone, Copy)]
struct CopyRect {
    origin: Origin3d,
    extent: Extent3d,
    layout: TexelCopyBufferLayout,
}

impl CopyRect {
    // All packing uses logical XY rectangles. Reinterpret each row as one
    // depth slice only when encoding against an XZ view.
    fn physical(mut self, plane: Plane) -> Self {
        if plane == Plane::Xz {
            self.origin.z = self.origin.y;
            self.origin.y = 0;
            self.extent = plane.size(self.extent.width, self.extent.height);
            self.layout.rows_per_image = Some(1);
        }
        self
    }
}

#[derive(Default)]
struct Plan {
    staging: Vec<u8>,
    runs: [Vec<CopyRect>; 3],
    written: usize,
}
impl Plan {
    fn add(&mut self, run: usize, x: usize, y: usize, width: usize, raw: &[u8]) {
        assert!(width > 0 && width <= AW && x <= AW - width);
        assert!(!raw.is_empty() && raw.len().is_multiple_of(width));
        let height = raw.len() / width;
        assert!(height <= AH && y <= AH - height);
        let pitch = width.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT as usize);
        self.runs[run].push(CopyRect {
            origin: Origin3d {
                x: x as u32,
                y: y as u32,
                z: 0,
            },
            extent: extent(width as u32, height as u32, 1),
            layout: TexelCopyBufferLayout {
                offset: self.staging.len() as u64,
                bytes_per_row: Some(pitch as u32),
                rows_per_image: Some(height as u32),
            },
        });
        self.written += raw.len();
        for row in raw.chunks_exact(width) {
            self.staging.extend_from_slice(row);
            self.staging
                .resize(self.staging.len() + pitch - width, 0xfe);
        }
    }

    fn build(case: Case, book: &[u8]) -> Self {
        assert_eq!(book.len(), BOOK);
        let mut p = Plan::default();
        for run in 0..3 {
            let cold = run == 0 && case != Case::Warm;
            let mut stream: Vec<_> = (run * STREAM..((run + 1) * STREAM).min(2000))
                .flat_map(mask)
                .collect();
            if cold {
                stream.extend((2000..2015).flat_map(mask));
                let pins: Vec<_> = (2015..2035).map(mask).collect();
                if case == Case::Vertical {
                    p.add(run, 500, 0, 12, pins.as_flattened());
                } else {
                    let mut folded = Vec::with_capacity(20 * SLOT);
                    for row in 0..12 {
                        for pin in &pins {
                            folded.extend_from_slice(&pin[row * 24..][..24]);
                        }
                    }
                    if case == Case::Fresh {
                        // Exclusive ownership of a new texture, including all gaps.
                        // Build the entire first image in the first staging slice.
                        p.add(0, 0, 0, AW, &seed());
                        for (row, src) in folded.chunks(480).enumerate() {
                            p.staging[(500 + row) * AW..][..480].copy_from_slice(src);
                        }
                        for (row, src) in stream[..B].chunks(512).enumerate() {
                            p.staging[row * AW + 512..][..512].copy_from_slice(src);
                        }
                        for (row, (left, right)) in
                            book.chunks(256).zip(stream[B..].chunks(256)).enumerate()
                        {
                            let start = (256 + row) * AW + 512;
                            p.staging[start..][..256].copy_from_slice(left);
                            p.staging[start + 256..][..right.len()].copy_from_slice(right);
                        }
                        continue;
                    }
                    p.add(run, 0, 500, 480, &folded);
                }
                if case == Case::Coalesced {
                    // Only the cold owner may replace B, C1 and the C2 prefix together.
                    assert_eq!(stream.len(), LINEAR * SLOT);
                    let mut frame = stream[..B].to_vec();
                    for (left, right) in book.chunks(256).zip(stream[B..].chunks(256)) {
                        frame.extend_from_slice(left);
                        frame.extend_from_slice(right);
                    }
                    let (full, tail) = frame.split_at(511 * 512);
                    p.add(run, 512, 0, 512, full);
                    p.add(run, 512, 511, 320, tail);
                    continue;
                }
                p.add(run, 512, 256, 256, book);
            }
            let slots = if cold { LINEAR } else { [667, 667, 666][run] };
            assert_eq!(stream.len(), slots * SLOT);
            let rows = (stream.len() - B) / 256;
            let end = B + rows * 256;
            p.add(run, 512, 0, 512, &stream[..B]);
            p.add(run, 768, 256, 256, &stream[B..end]);
            p.add(run, 768, 256 + rows, stream.len() - end, &stream[end..]);
        }
        let expected = match case {
            Case::Vertical => (11, 651616, 769280),
            Case::Folded => (11, 651616, 652544),
            Case::Coalesced => (9, 651616, 652544),
            Case::Warm => (9, 576000, 576512),
            Case::Fresh => (7, 908192, 908544),
        };
        assert_eq!(p.totals(), expected);
        p
    }

    fn totals(&self) -> (usize, usize, usize) {
        (
            self.runs.iter().map(Vec::len).sum(),
            self.written,
            self.staging.len(),
        )
    }
}

// Independent byte scatter. Never derive expected atlas contents from copies,
// shader addresses, or staging bytes. The warm setup seeds pins and C1 only.
fn place(atlas: &mut [u8], case: Case, slot: usize, bytes: &[u8; SLOT]) {
    for (k, &byte) in bytes.iter().enumerate() {
        let i = slot * SLOT + k;
        let (x, y) = if slot < LINEAR {
            if i < B {
                (512 + i % 512, i / 512)
            } else {
                (768 + i % 256, 256 + (i - B) / 256)
            }
        } else if case == Case::Vertical {
            (500 + k % 12, (slot - LINEAR) * 24 + k / 12)
        } else {
            ((slot - LINEAR) * 24 + k % 24, 500 + k / 24)
        };
        atlas[y * AW + x] = byte;
    }
}

fn seed() -> Vec<u8> {
    let mut atlas = vec![0xcd; AW * AH];
    for y in 0..500 {
        for x in 0..500 {
            if x % 25 < 24 && y % 25 < 24 {
                atlas[y * AW + x] = ((x * 37 + y * 61) % 193) as u8;
            }
        }
    }
    atlas
}

fn oracle(case: Case, book: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let cold = seed();
    let mut atlas = cold.clone();
    for (row, src) in book.chunks(256).enumerate() {
        atlas[(row + 256) * AW + 512..][..256].copy_from_slice(src);
    }
    for slot in STREAM..RESIDENT {
        place(&mut atlas, case, slot, &mask(2000 + slot - STREAM));
    }
    let initial = if case == Case::Warm {
        atlas.clone()
    } else {
        cold
    };
    let mut expected = vec![0u8; W * H * 3];
    for (run, output) in expected.chunks_mut(W * H).enumerate() {
        for slot in 0..RESIDENT {
            let number = match slot {
                STREAM.. => 2000 + slot - STREAM,
                666 if run == 2 => 1333, // run 3 leaves this slot live
                _ => run * STREAM + slot,
            };
            let bytes = mask(number);
            place(&mut atlas, case, slot, &bytes);
            for (k, &b) in bytes.iter().enumerate() {
                let x = (slot % 32) * 24 + 2 * (k % 12);
                let y = (slot / 32) * 24 + k / 12;
                output[y * W + AW + x..][..2].copy_from_slice(&[b & 15, b >> 4]);
            }
        }
        for (y, row) in atlas.chunks(AW).enumerate() {
            output[y * W..][..AW].copy_from_slice(row);
        }
        for i in 0..3200 {
            let cell = i / 8;
            let x = cell % 20 * 25 + (i % 2) * 23;
            let y = cell / 20 * 25 + (i / 2 % 2) * 23;
            output[(AH + i / AW) * W + i % AW] = initial[y * AW + x];
        }
    }
    (initial, expected)
}

fn records(case: Case) -> Vec<u8> {
    let mut data = vec![0xff; 24 * (RESIDENT + 1)];
    for slot in 0..RESIDENT {
        let payload = if slot < LINEAR {
            (slot * SLOT) as u32
        } else {
            let index = (slot - LINEAR) as u32;
            if case == Case::Vertical {
                0x8000_0000 | ((24 * index) << 16) | 500
            } else {
                0xc000_0000 | (500 << 16) | (24 * index)
            }
        };
        data[slot * 24 + 12..][..4].copy_from_slice(&payload.to_le_bytes());
    }
    data
}

fn linear_sampler(device: &Device) -> Sampler {
    device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    })
}

fn initialize(gpu: &Gpu, atlas: &Texture, data: &[u8]) {
    gpu.queue.write_texture(
        atlas.as_image_copy(),
        data,
        TexelCopyBufferLayout {
            bytes_per_row: Some(AW as u32),
            rows_per_image: Some(atlas.height()),
            ..Default::default()
        },
        atlas.size(),
    );
}

fn pipeline(device: &Device, shader: ShaderModuleDescriptor<'_>) -> RenderPipeline {
    let module = device.create_shader_module(shader);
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
            targets: &[Some(ColorTargetState {
                format: TextureFormat::R8Uint,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        multisample: Default::default(),
        depth_stencil: None,
        multiview_mask: None,
        cache: None,
    })
}

fn verify(gpu: &Gpu, pipeline: &RenderPipeline, plane: Plane, case: Case) {
    let book: Vec<_> = (0..BOOK)
        .map(|i| ((i * 47 + i / 256 * 29) & 255) as u8)
        .collect();
    let plan = Plan::build(case, &book);
    let (initial, expected) = oracle(case, &book);
    let atlas = gpu.texture(
        plane.size(AW as u32, AH as u32),
        TextureFormat::R8Unorm,
        1,
        ATLAS,
    );
    let output = gpu.texture(
        extent(W as u32, (H * 3) as u32, 1),
        TextureFormat::R8Uint,
        1,
        OUTPUT,
    );
    let out = output.create_view(&Default::default());
    let records = gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: None,
        contents: &records(case),
        usage: BufferUsages::STORAGE,
    });
    let sampler = linear_sampler(&gpu.device);
    let bind = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: records.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(&atlas.create_view(&Default::default())),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(&sampler),
            },
        ],
    });
    let staging = gpu.upload(&plan.staging);
    // Fresh exercises the first actual use. Other cases have a seeded texture.
    if case != Case::Fresh {
        initialize(gpu, &atlas, &initial);
    }
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    for (run, rects) in plan.runs.iter().enumerate() {
        for rect in rects {
            let rect = rect.physical(plane);
            encoder.copy_buffer_to_texture(
                TexelCopyBufferInfo {
                    buffer: &staging,
                    layout: rect.layout,
                },
                TexelCopyTextureInfo {
                    origin: rect.origin,
                    ..atlas.as_image_copy()
                },
                rect.extent,
            );
        }
        let load = if run == 0 {
            LoadOp::Clear(Color::TRANSPARENT)
        } else {
            LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &out,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load,
                    store: StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.set_viewport(0., (run * H) as f32, W as f32, H as f32, 0., 1.);
        pass.draw(0..6, 0..RESIDENT as u32 + 1);
    }
    let check = gpu.readback(&mut encoder, &output, 0, expected);
    let checked = gpu.verify(encoder, &[check]);
    let (copies, written, staged) = plan.totals();
    println!(
        "PASS {plane:?} {case:?} copies={copies} written={written} staged={staged} draws=3 breaks=2 checked={checked} mismatches=0"
    );
}

fn run(plane: Plane) -> Result<(), ExitCode> {
    let mut limits = Limits::downlevel_defaults();
    if plane == Plane::Xz {
        limits.max_texture_dimension_3d = AW as u32;
    }
    let gpu = open_with_limits(
        Features::empty(),
        &[
            (TextureFormat::R8Unorm, ATLAS),
            (TextureFormat::R8Uint, OUTPUT),
        ],
        limits,
    )?;
    let pipeline = pipeline(
        &gpu.device,
        ShaderModuleDescriptor {
            label: None,
            source: ShaderSource::Wgsl(plane.shader().into()),
        },
    );
    for case in CASES {
        verify(&gpu, &pipeline, plane, case);
    }
    if plane == Plane::Xz {
        filter::verify(&gpu);
    }
    Ok(())
}

fn main() -> ExitCode {
    // Opening the ordinary XY device first keeps its results available even
    // when an adapter cannot meet the extra XZ limit. A partial run exits 77.
    run(Plane::Xy)
        .and_then(|()| run(Plane::Xz))
        .map_or_else(|code| code, |()| ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replay_all_copies_without_an_adapter() {
        let book: Vec<_> = (0..BOOK).map(|i| (i ^ (i >> 8)) as u8).collect();
        for (case, plane) in CASES
            .into_iter()
            .flat_map(|case| [Plane::Xy, Plane::Xz].map(|plane| (case, plane)))
        {
            let plan = Plan::build(case, &book);
            let (mut actual, expected) = oracle(case, &book);
            if case == Case::Fresh {
                actual.fill(0);
                assert_eq!(plan.runs[0].len(), 1);
                assert_eq!(
                    plan.runs[0][0].physical(plane).extent,
                    plane.size(1024, 512)
                );
            }
            let mut cursor = 0;
            for (run, rects) in plan.runs.iter().enumerate() {
                for rect in rects {
                    let rect = rect.physical(plane);
                    assert_eq!(rect.layout.offset, cursor as u64);
                    assert_eq!(rect.layout.rows_per_image, Some(rect.extent.height));
                    let pitch = rect.layout.bytes_per_row.unwrap() as usize;
                    let width = rect.extent.width as usize;
                    let x = rect.origin.x as usize;
                    let (first, rows) = match plane {
                        Plane::Xy => {
                            assert_eq!((rect.origin.z, rect.extent.depth_or_array_layers), (0, 1));
                            (rect.origin.y, rect.extent.height)
                        }
                        Plane::Xz => {
                            assert_eq!((rect.origin.y, rect.extent.height), (0, 1));
                            (rect.origin.z, rect.extent.depth_or_array_layers)
                        }
                    };
                    for y in first..first + rows {
                        let start = y as usize * AW + x;
                        actual[start..][..width].copy_from_slice(&plan.staging[cursor..][..width]);
                        cursor += pitch;
                    }
                }
                for (y, row) in actual.chunks(AW).enumerate() {
                    assert_eq!(
                        row,
                        &expected[(run * H + y) * W..][..AW],
                        "{case:?} {run} {y}"
                    );
                }
            }
            assert_eq!(cursor, plan.staging.len());
        }
    }
}
