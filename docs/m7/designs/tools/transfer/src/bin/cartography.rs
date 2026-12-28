//! D19 cartography. Check every gathered lane, seam and clamped edge.
#![forbid(unsafe_code)]
use m7_transfer_probe::{Gpu, extent, open_with_limits};
use std::process::ExitCode;
use wgpu::*;

const SRC: TextureUsages = TextureUsages::TEXTURE_BINDING.union(TextureUsages::COPY_DST);
const DST: TextureUsages = TextureUsages::RENDER_ATTACHMENT.union(TextureUsages::COPY_SRC);
const W: usize = 257;
const H: usize = 257 * 2 + 129;
const TILE: usize = 256 * 256 * 2;

fn bytes() -> Vec<u8> {
    let mut seed = 151_u64;
    (0..TILE + 128 * 128)
        .map(|_| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 56) as u8
        })
        .collect()
}

// Logical row-major bytes only. Gather order is (left,bottom), (right,bottom),
// (right,top), (left,top). Cover footprints crossing all four logical borders.
fn expected(input: &[u8]) -> Vec<u8> {
    let mut out = vec![73; W * H * 4];
    for (offset, channels, channel, side, base) in [
        (0, 2, 0, 256, 0),
        (0, 2, 1, 256, 257),
        (TILE, 1, 0, 128, 514),
    ] {
        for y in 0usize..=side {
            for x in 0usize..=side {
                let (x0, x1) = (x.saturating_sub(1usize), x.min(side - 1));
                let (y0, y1) = (y.saturating_sub(1usize), y.min(side - 1));
                let lanes = [(x0, y1), (x1, y1), (x1, y0), (x0, y0)]
                    .map(|(a, b)| input[offset + (b * side + a) * channels + channel]);
                out[((base + y) * W + x) * 4..][..4].copy_from_slice(&lanes);
            }
        }
    }
    out
}

// Identical row-major source bytes. Only square fog has a short physical row.
fn stage(input: &[u8], packed: bool) -> Vec<u8> {
    assert_eq!(input.len(), TILE + 128 * 128);
    if packed {
        return input.to_vec();
    }
    let mut out = input[..TILE].to_vec();
    for row in input[TILE..].as_chunks::<128>().0 {
        out.extend_from_slice(row);
        out.resize(out.len() + 128, 0xfe);
    }
    out
}

fn pipeline(device: &Device) -> RenderPipeline {
    let module = device.create_shader_module(include_wgsl!("cartography.wgsl"));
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
                format: TextureFormat::Rgba8Uint,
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

// Row-major bytes are unchanged by packing. Each run owns the full
// destination span, including both halves of any shared RGBA texel.
struct Run {
    plane: usize,
    offset: u64,
    pitch: u32,
    origin: Origin3d,
    size: Extent3d,
}

#[derive(Default)]
struct Batch {
    runs: Vec<Run>,
    staging: Vec<u8>,
}

impl Batch {
    fn cold(input: &[u8], packed: bool, textures: &[Texture; 2]) -> Self {
        let staging = stage(input, packed);
        let mut runs = Vec::new();
        let mut offset = 0;
        for (plane, texture) in textures.iter().enumerate() {
            let row = texture.width() * texture.format().block_copy_size(None).unwrap();
            let pitch = row.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT);
            runs.push(Run {
                plane,
                offset,
                pitch,
                origin: Origin3d::ZERO,
                size: texture.size(),
            });
            offset += u64::from(pitch) * u64::from(texture.height());
        }
        assert_eq!(offset, staging.len() as u64);
        Self { runs, staging }
    }

    fn dirty(input: &mut [u8], packed: bool, single_rows: bool) -> Self {
        Self::dirty_rects(
            input,
            packed,
            single_rows,
            &[
                (0, 0, 512, 2, 3usize..15, 30usize..35),
                (1, TILE, 128, 1, 7..18, 14..17),
            ],
        )
    }

    fn dirty_rects(
        input: &mut [u8],
        packed: bool,
        single_rows: bool,
        rects: &[(usize, usize, usize, usize, std::ops::Range<usize>, std::ops::Range<usize>)],
    ) -> Self {
        assert!(!packed || single_rows);
        let mut batch = Self::default();
        // Half-open rectangles. Straddle both folds. Leave the other
        // half of the left and right edge pairs unchanged on every row.
        for &(plane, base, stride, bpp, ref xs, ref ys) in rects {
            let pairs = packed && plane == 0;
            let lo = if pairs { xs.start & !1 } else { xs.start };
            let hi = if pairs {
                xs.end.next_multiple_of(2)
            } else {
                xs.end
            };
            let width = if pairs { (hi - lo) / 2 } else { hi - lo };
            let row_bytes = width * if pairs { 4 } else { bpp };
            let pitch = row_bytes.next_multiple_of(COPY_BYTES_PER_ROW_ALIGNMENT as usize) as u32;
            let start = batch.staging.len();
            for y in ys.clone() {
                let row = base + y * stride;
                for byte in &mut input[row + xs.start * bpp..row + xs.end * bpp] {
                    *byte ^= 0xff;
                }
                if single_rows {
                    let idx = (row - base + lo * bpp) / if pairs { 4 } else { 1 };
                    let columns = if pairs { 4096 } else { 2048 };
                    let (u, v) = if packed {
                        (idx % columns, idx / columns)
                    } else {
                        (lo, y)
                    };
                    batch.runs.push(Run {
                        plane,
                        offset: batch.staging.len() as u64,
                        pitch,
                        origin: Origin3d {
                            x: u as u32,
                            y: v as u32,
                            z: 0,
                        },
                        size: extent(width as u32, 1, 1),
                    });
                }
                batch
                    .staging
                    .extend_from_slice(&input[row + lo * bpp..row + hi * bpp]);
                // Single rows use explicit pitch but only the live source
                // span. Multi-row copies pad each row to the computed 256B-aligned pitch.
                let alignment = if single_rows { 4 } else { pitch as usize };
                batch
                    .staging
                    .resize(batch.staging.len().next_multiple_of(alignment), 0xfe);
            }
            if !single_rows {
                batch.runs.push(Run {
                    plane,
                    offset: start as u64,
                    pitch,
                    origin: Origin3d {
                        x: lo as u32,
                        y: ys.start as u32,
                        z: 0,
                    },
                    size: extent(width as u32, ys.len() as u32, 1),
                });
            }
        }
        batch
    }

    fn encode(&self, gpu: &Gpu, encoder: &mut CommandEncoder, textures: &[Texture; 2]) -> u32 {
        if self.runs.is_empty() {
            assert!(self.staging.is_empty());
            return 0;
        }
        let upload = gpu.upload(&self.staging);
        let mut written = 0;
        for run in &self.runs {
            let texture = &textures[run.plane];
            let row = run.size.width * texture.format().block_copy_size(None).unwrap();
            assert!(row <= run.pitch);
            assert!(
                run.offset + u64::from(run.size.height - 1) * u64::from(run.pitch) + u64::from(row)
                    <= upload.size()
            );
            written += run.size.height * row;
            encoder.copy_buffer_to_texture(
                TexelCopyBufferInfo {
                    buffer: &upload,
                    layout: TexelCopyBufferLayout {
                        offset: run.offset,
                        bytes_per_row: Some(run.pitch),
                        rows_per_image: Some(run.size.height),
                    },
                },
                TexelCopyTextureInfo {
                    origin: run.origin,
                    ..texture.as_image_copy()
                },
                run.size,
            );
        }
        written
    }
}

fn verify(gpu: &Gpu, pipeline: &RenderPipeline, packed: bool) {
    let device = &gpu.device;
    let (tile_size, format, fog_size) = if packed {
        (
            extent(4096, 8, 1),
            TextureFormat::Rgba8Unorm,
            extent(2048, 8, 1),
        )
    } else {
        (
            extent(256, 256, 1),
            TextureFormat::Rg8Unorm,
            extent(128, 128, 1),
        )
    };
    let map = gpu.texture(tile_size, format, 1, SRC);
    let fog = gpu.texture(fog_size, TextureFormat::R8Unorm, 1, SRC);
    let textures = [map, fog];
    let mut input = bytes();
    let out = gpu.texture(
        extent(W as u32, H as u32, 1),
        TextureFormat::Rgba8Uint,
        1,
        DST,
    );
    let sampler = device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    });
    let bind = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: BindingResource::TextureView(
                    &textures[0].create_view(&Default::default()),
                ),
            },
            BindGroupEntry {
                binding: 1,
                resource: BindingResource::TextureView(
                    &textures[1].create_view(&Default::default()),
                ),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::Sampler(&sampler),
            },
        ],
    });
    // Separate submissions force each readback to see just that revision.
    for phase in ["cold", "dirty", "warm", "square_rows"] {
        let batch = match phase {
            "cold" => Batch::cold(&input, packed, &textures),
            "dirty" => Batch::dirty(&mut input, packed, packed),
            "warm" => Batch::default(),
            // Repeat the same edit in reverse at the packed copy count.
            "square_rows" if !packed => Batch::dirty(&mut input, false, true),
            _ => continue,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let written = batch.encode(gpu, &mut encoder, &textures);
        let copies = batch.runs.len();
        let staged = batch.staging.len();
        let counts = match (phase, packed) {
            ("cold", true) => (2, 147456, 147456),
            ("cold", false) => (2, 147456, 163840),
            ("dirty", true) => (8, 173, 176),
            ("dirty", false) => (2, 153, 2048),
            ("square_rows", false) => (8, 153, 156),
            _ => (0, 0, 0),
        };
        assert_eq!((copies, written, staged), counts);
        {
            let view = out.create_view(&Default::default());
            let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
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
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..3, 0..1);
        }
        let check = gpu.readback(&mut encoder, &out, 0, expected(&input));
        let checked = gpu.verify(encoder, &[check]);
        println!(
            "PASS packed={packed} phase={phase} copies={copies} written={written} staged={staged} lanes={} checked={checked} mismatches=0",
            4 * (257 * 257 * 2 + 129 * 129)
        );
    }
}

fn main() -> ExitCode {
    let gpu = match open_with_limits(
        Features::empty(),
        &[
            (TextureFormat::Rg8Unorm, SRC),
            (TextureFormat::R8Unorm, SRC),
            (TextureFormat::Rgba8Unorm, SRC),
            (TextureFormat::Rgba8Uint, DST),
        ],
        Limits {
            max_texture_dimension_2d: 4096,
            ..Limits::downlevel_defaults()
        },
    ) {
        Ok(gpu) => gpu,
        Err(code) => return code,
    };
    assert!(gpu.device.limits().max_texture_dimension_2d >= 4096);
    let pipeline = pipeline(&gpu.device);
    for packed in [false, true] {
        verify(&gpu, &pipeline, packed);
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pitch_and_channel_ownership() {
        let source = bytes();
        let packed = stage(&source, true);
        assert_eq!(packed.len(), 147456);
        let square = stage(&source, false);
        assert_eq!(square.len(), 163840);
        for y in 0..256usize {
            for x in 0..256usize {
                let u = (y & 31) * 128 + (x >> 1);
                let v = y >> 5;
                let i = (v * 4096 + u) * 4 + 2 * (x & 1);
                assert_eq!(i, (y * 256 + x) * 2);
                assert_eq!(&packed[i..i + 2], &square[i..i + 2]);
            }
        }
        for y in 0..128usize {
            let u = (y & 15) * 128;
            let v = y >> 4;
            let dst = TILE + v * 2048 + u;
            let src = TILE + y * 256;
            assert_eq!(dst, TILE + y * 128);
            assert_eq!(&packed[dst..dst + 128], &square[src..src + 128]);
            assert_eq!(square[src + 128..src + 256], [0xfe; 128]);
        }
    }

    #[test]
    fn dirty_matches_the_logical_edit_and_preserves_shared_edges() {
        for (packed, single_rows, stage_bytes) in
            [(false, false, 2048), (false, true, 156), (true, true, 176)]
        {
            let mut source = bytes();
            let mut replay = source.clone();
            let batch = Batch::dirty(&mut source, packed, single_rows);
            assert_eq!(batch.staging.len(), stage_bytes);
            assert_eq!(batch.runs.len(), if single_rows { 8 } else { 2 });
            for (i, (&before, &after)) in replay.iter().zip(&source).enumerate() {
                let dirty = if i < TILE {
                    (30..35).contains(&(i / 512)) && (6..30).contains(&(i % 512))
                } else {
                    (14..17).contains(&((i - TILE) / 128)) && (7..18).contains(&(i % 128))
                };
                assert_eq!(after, if dirty { !before } else { before });
            }
            for run in &batch.runs {
                let (base, stride, bpp) = match (run.plane, packed) {
                    (0, true) => (0, 16384, 4),
                    (0, false) => (0, 512, 2),
                    (1, true) => (TILE, 2048, 1),
                    (1, false) => (TILE, 128, 1),
                    _ => unreachable!(),
                };
                assert_eq!(run.offset % 4, 0);
                assert_eq!(run.pitch, 256);
                let len = run.size.width as usize * bpp;
                for row in 0..run.size.height {
                    let read = run.offset as usize + (run.pitch * row) as usize;
                    let write =
                        base + (run.origin.y + row) as usize * stride + run.origin.x as usize * bpp;
                    replay[write..write + len].copy_from_slice(&batch.staging[read..read + len]);
                }
            }
            assert!(replay == source);
        }
    }

    #[test]
    fn asymmetric_footprint_and_clamp_order() {
        let mut source = vec![0; TILE + 128 * 128];
        for (dx, dy, code) in [(0, 0, 1), (1, 0, 2), (0, 1, 3), (1, 1, 4)] {
            source[((31 + dy) * 256 + 1 + dx) * 2 + 1] = code;
            source[TILE + (15 + dy) * 128 + 5 + dx] = code + 4;
        }
        source[0] = 21;
        source[TILE - 1] = 27;
        let out = expected(&source);
        let lanes = |x: usize, y: usize| &out[(y * W + x) * 4..][..4];
        assert_eq!(lanes(2, 257 + 32), [3, 4, 2, 1]);
        assert_eq!(lanes(6, 514 + 16), [7, 8, 6, 5]);
        assert_eq!(lanes(0, 0), [21; 4]);
        assert_eq!(lanes(256, 257 + 256), [27; 4]);
    }

    #[test]
    fn wide_dirty_rect_exceeding_128_texels_uses_512b_pitch() {
        // PROTO-H08: plane 0 (Rg8Unorm, 2 B/texel) width > 128 needs 512 B pitch, not 256 B.
        let mut source = bytes();
        let mut replay = source.clone();
        let batch = Batch::dirty_rects(&mut source, false, false, &[(0, 0, 512, 2, 0..200, 10..14)]);
        assert_eq!(batch.runs.len(), 1);
        let run = &batch.runs[0];
        assert_eq!(run.pitch, 512);
        assert_eq!(batch.staging.len(), 4 * 512);
        let len = run.size.width as usize * 2;
        assert!(len <= run.pitch as usize);
        for row in 0..run.size.height {
            let read = run.offset as usize + (run.pitch * row) as usize;
            let write = (run.origin.y + row) as usize * 512 + run.origin.x as usize * 2;
            replay[write..write + len].copy_from_slice(&batch.staging[read..read + len]);
        }
        assert!(replay == source);
    }
}
