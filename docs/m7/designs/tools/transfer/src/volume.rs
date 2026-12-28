//! Compare whole physical volumes, including clean neighbors and reserved lanes.
use super::*;
use m7_transfer_probe::DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT;

pub fn run(gpu: &Gpu) {
    for shape in [
        Layout::Packed,
        Layout::Vertical,
        Layout::Transposed,
        Layout::SingleX,
        Layout::Climb,
        Layout::Desktop,
        Layout::Alternate,
    ] {
        for mode in [Mode::Pitched, Mode::Tight] {
            gi(gpu, shape, mode);
        }
    }
    gi(gpu, Layout::Alternate, Mode::Merged);
    for shape in [
        Layout::Alternate,
        Layout::Transposed,
        Layout::SingleX,
        Layout::Climb,
    ] {
        gi(gpu, shape, Mode::Lanes);
    }
    bricks(gpu, false);
    for count in [24, 16] {
        let sparse: Vec<_> = (0..count).filter(|s| (s + s / 8) % 2 == 0).collect();
        layers(gpu, count, &sparse);
    }
}

fn copy(
    commands: &mut CommandEncoder,
    source: &Buffer,
    offset: u64,
    dest: &Texture,
    origin: Origin3d,
    size: Extent3d,
) {
    // Metal gets an explicit stride even for a single row. A one-row, one-slice
    // region consumes only its actual texels, including the final region.
    commands.copy_buffer_to_texture(
        TexelCopyBufferInfo {
            buffer: source,
            layout: TexelCopyBufferLayout {
                offset,
                bytes_per_row: Some(256),
                rows_per_image: Some(size.height),
            },
        },
        TexelCopyTextureInfo {
            origin,
            ..dest.as_image_copy()
        },
        size,
    );
}

#[derive(Clone, Copy, Debug)]
enum Layout {
    Packed,
    Vertical,
    Transposed,
    SingleX,
    Climb,
    Desktop,
    Alternate,
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Pitched,
    Tight,
    Merged,
    Lanes,
}

impl Layout {
    fn dimensions(self) -> Extent3d {
        match self {
            Self::Packed => extent(64, 12, 4),
            Self::Vertical => extent(64, 8, 8),
            Self::Transposed | Self::SingleX | Self::Climb => extent(12, 16, 16),
            Self::Desktop => extent(32, 36, 32),
            Self::Alternate => extent(32, 32, 36),
        }
    }

    fn runs(self) -> (u32, Vec<Origin3d>) {
        match self {
            // One z for every slab row, traversing all four x blocks.
            Self::Packed => (
                16,
                (0..12)
                    .map(|y| {
                        let z = (5 * y + 3) % 16;
                        Origin3d {
                            x: 16 * (z / 4),
                            y,
                            z: z % 4,
                        }
                    })
                    .collect(),
            ),
            // Fine cascade, exposed column x=13 at every logical z.
            Self::Vertical => (
                6,
                (0..16)
                    .map(|z| Origin3d {
                        x: 8 * (2 * (z / 8) + 13 / 8),
                        y: 13 % 8,
                        z: z % 8,
                    })
                    .collect(),
            ),
            // (6 * cascade + logical_y, logical_x, logical_z).
            Self::Transposed => (
                6,
                [4, 5]
                    .into_iter()
                    .flat_map(|y| (0..16).map(move |z| Origin3d { x: 0, y, z }))
                    .collect(),
            ),
            Self::SingleX => (6, (0..16).map(|z| Origin3d { x: 0, y: 4, z }).collect()),
            // Twelve of sixteen X columns of the newly exposed fine Y slab.
            Self::Climb => (
                1,
                (0..16)
                    .flat_map(|z| (2..14).map(move |y| Origin3d { x: 5, y, z }))
                    .collect(),
            ),
            // (logical_x, logical_z, 12 * cascade + logical_y).
            Self::Alternate => (
                32,
                (0..72)
                    .map(|i| Origin3d {
                        x: 0,
                        y: i % 32,
                        z: 1 + i / 32,
                    })
                    .collect(),
            ),
            Self::Desktop => (
                32,
                [5, 26]
                    .into_iter()
                    .flat_map(|z| (0..36).map(move |y| Origin3d { x: 0, y, z }))
                    .collect(),
            ),
        }
    }

    // Invert the physical layout separately from the encoder's scatter list.
    fn dirty(self, x: u32, y: u32, z: u32) -> bool {
        match self {
            Self::Packed => x / 16 * 4 + z == (5 * y + 3) % 16,
            Self::Vertical => x % 8 < 6 && x / 32 == 0 && (x / 8 % 2) * 8 + y == 13,
            Self::Transposed => x < 6 && matches!(y, 4 | 5),
            Self::SingleX => x < 6 && y == 4,
            Self::Climb => x == 5 && (2..14).contains(&y),
            Self::Desktop => matches!(z, 5 | 26),
            Self::Alternate => matches!(z, 1 | 2) || z == 3 && y < 8,
        }
    }
}

fn code(n: u32) -> u8 {
    // Vary high address bits too. Reserve the noncanonical SNORM byte for padding.
    let v = (n ^ (n >> 16)).wrapping_mul(0x9e37_79b9);
    let b = (v ^ (v >> 19)) as u8;
    if b == 0x80 { 0x81 } else { b }
}

fn probe(plane: u32, x: u32, y: u32, z: u32) -> [u8; 4] {
    let id = x + 64 * (y + 36 * (z + 36 * plane));
    let mut raw: [u8; 4] = std::array::from_fn(|i| code(4 * id + i as u32));
    if plane.is_multiple_of(2) {
        // Canonical RGB9E5. A conversion may otherwise halve the exponent
        // scale and double all mantissas without changing the decoded RGB.
        raw[1] |= 1; // Set bit 8 of the red mantissa.
    }
    raw
}

struct Region {
    plane: usize,
    offset: usize,
    origin: Origin3d,
}

struct Batch {
    size: Extent3d,
    regions: Vec<Region>,
    bytes: Vec<u8>,
}

// Fixed fixtures only. Collapse a run group into one D3 region after checking
// every destination coordinate. For Lanes, interleave the two planes and all
// groups in a single writer's 256 B rows. Other modes store whole groups serially.
fn plan(layout: Layout, mode: Mode, stride: u32, width: u32, runs: &[Origin3d]) -> Vec<Batch> {
    let limit = match (mode, layout) {
        (Mode::Lanes, Layout::Alternate) => 64,
        (Mode::Lanes, _) => runs.len(),
        _ => 32,
    };
    let mut batches = Vec::new();
    for batch in runs.chunks(limit) {
        let (h, d) = match (mode, layout) {
            (Mode::Lanes, Layout::Alternate) => (batch.len().min(32), batch.len().div_ceil(32)),
            (Mode::Lanes, Layout::Transposed) => (1, 8),
            (Mode::Lanes, Layout::SingleX) => (1, 4),
            (Mode::Lanes, Layout::Climb) => (6, 1),
            (Mode::Lanes, _) => panic!("unsupported lane geometry"),
            (Mode::Merged, _) => (batch.len(), 1),
            _ => (1, 1),
        };
        let rows = h * d;
        assert!(batch.len().is_multiple_of(rows));
        let count = 2 * batch.len() / rows;
        let payload = width as usize * 4;
        let (step, len) = if matches!(mode, Mode::Lanes) {
            assert!(count * payload <= 256, "overlapping source lanes");
            (payload, (rows - 1) * 256 + count * payload)
        } else {
            (stride as usize * rows, stride as usize * rows * count)
        };
        assert!(len <= 16 * 1024, "slab exceeds scratch limit");
        let mut bytes = vec![0x80; len];
        let mut regions = Vec::new();
        for plane in 0..2 {
            for group in batch.chunks_exact(rows) {
                let offset = regions.len() * step;
                let origin = group[0];
                assert!(offset + (rows - 1) * 256 + payload <= len);
                regions.push(Region {
                    plane,
                    offset,
                    origin,
                });
                for (j, &p) in group.iter().enumerate() {
                    assert_eq!(
                        p,
                        Origin3d {
                            x: origin.x,
                            y: origin.y + (j % h) as u32,
                            z: origin.z + (j / h) as u32
                        }
                    );
                    let start = offset + j * 256;
                    for x in 0..width {
                        let pos = start + x as usize * 4;
                        bytes[pos..pos + 4].copy_from_slice(&probe(
                            plane as u32 + 2,
                            p.x + x,
                            p.y,
                            p.z,
                        ));
                    }
                }
            }
        }
        batches.push(Batch {
            size: extent(width, h as u32, d as u32),
            regions,
            bytes,
        });
    }
    batches
}

fn gi(gpu: &Gpu, layout: Layout, mode: Mode) {
    let size = layout.dimensions();
    let (width, runs) = layout.runs();
    let stride = if matches!(mode, Mode::Tight) {
        4 * width
    } else {
        256
    };
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    let formats = [TextureFormat::Rgb9e5Ufloat, TextureFormat::Rgba8Snorm];
    let textures = formats.map(|format| gpu.texture(size, format, 1, VOLUME_USAGE));
    for (plane, texture) in textures.iter().enumerate() {
        let mut initial = Vec::new();
        for z in 0..size.depth_or_array_layers {
            for y in 0..size.height {
                for x in 0..size.width {
                    initial.extend(probe(plane as u32, x, y, z));
                }
                initial.resize(initial.len() + 256 - size.width as usize * 4, 0x80);
            }
        }
        copy(
            &mut commands,
            &gpu.upload(&initial),
            0,
            texture,
            Origin3d::ZERO,
            size,
        );
    }

    // Preflight the complete plan. These uploads are distinct immutable sources
    // retained by wgpu through submission. No scratch reuse or residency credit.
    let batches = plan(layout, mode, stride, width, &runs);
    let staging_bytes: usize = batches.iter().map(|b| b.bytes.len()).sum();
    let copies: usize = batches.iter().map(|b| b.regions.len()).sum();
    for batch in batches {
        let buffer = gpu.upload(&batch.bytes);
        for r in batch.regions {
            copy(
                &mut commands,
                &buffer,
                r.offset as u64,
                &textures[r.plane],
                r.origin,
                batch.size,
            );
        }
    }

    let mut checks = Vec::new();
    for (plane, texture) in textures.iter().enumerate() {
        let mut expected = Vec::new();
        let mut changed = 0;
        for z in 0..size.depth_or_array_layers {
            for y in 0..size.height {
                for x in 0..size.width {
                    let dirty = layout.dirty(x, y, z);
                    changed += usize::from(dirty);
                    expected.extend(probe(plane as u32 + 2 * u32::from(dirty), x, y, z));
                }
            }
        }
        assert_eq!(changed, runs.len() * width as usize);
        checks.push(gpu.readback(&mut commands, texture, 0, expected));
    }
    println!("GI1 {layout:?} {mode:?} stride={stride} copies={copies} staging={staging_bytes}");
    let bytes = gpu.verify(commands, &checks);
    println!("PASS GI1 planes=2 bytes={bytes}");
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Full,
    Runs,
    Whole,
    Dense,
    Joined,
    Compact,
    /// Cross-API DX12-compliant 8-brick slab free-list coalescing route:
    /// packs dirty bricks into contiguous 8-brick (256x32x32 = 262,144 B) slabs so
    /// every `copy_buffer_to_texture` starts at an exact 512 B boundary with 0 B waste
    /// on full slabs (`ceil(n/8)` copies vs `n` fragmented copies).
    Dx12Slab,
    /// Comparison only. The compute scatter writes R32Uint, so no filtered sampler can
    /// read its result. `layers` tests the adopted R8Snorm array instead.
    /// Cross-API DX12-compliant tight linear staging route (32,768 B/brick = exact floor,
    /// e.g. 384 KiB for 12 sparse bricks vs 3.0 MiB for `Runs` = -87.5% staging), where
    /// every brick starts at `k * 32,768` (`% 512 == 0`) for 1-dispatch WebGPU-Core SSBO scatter.
    Dx12Linear,
}

/// 1-dispatch WebGPU-Core compute brick scatter (PROTO-C06):
/// Reads tightly packed 32 KiB/brick (`8,192` u32 words, `offset % 512 == 0`) from an SSBO
/// and scatters all dirty bricks in a single compute dispatch into an `r32uint` 3D storage
/// atlas (`64 x H x D` = 256 B/row exact, 4 texels/word = bit-exact raw bytes).
const BRICK_SCATTER_WGSL: &str = r#"
struct BrickDesc {
    src_word_offset: u32,
    dst_x_word: u32,
    dst_y: u32,
    dst_z: u32,
}
@group(0) @binding(0) var<storage, read> src_words: array<u32>;
@group(0) @binding(1) var<storage, read> descs: array<BrickDesc>;
@group(0) @binding(2) var dst_atlas: texture_storage_3d<r32uint, write>;

@compute @workgroup_size(8, 8, 1)
fn scatter_bricks(@builtin(global_invocation_id) gid: vec3u) {
    let brick_idx = gid.z / 32u;
    if brick_idx >= arrayLength(&descs) || gid.x >= 8u || gid.y >= 32u {
        return;
    }
    let lz = gid.z % 32u;
    let d = descs[brick_idx];
    let word = src_words[d.src_word_offset + (lz * 32u + gid.y) * 8u + gid.x];
    textureStore(dst_atlas, vec3u(d.dst_x_word + gid.x, d.dst_y + gid.y, d.dst_z + lz), vec4u(word, 0u, 0u, 0u));
}
"#;

fn dispatch_dx12_linear_scatter(
    gpu: &Gpu,
    size: Extent3d,
    plan: &[BrickCopy],
    tight_staging: &[u8],
    expected: &[u8],
) -> usize {
    use wgpu::util::DeviceExt;
    let storage_usage = TextureUsages::STORAGE_BINDING
        | TextureUsages::COPY_SRC
        | TextureUsages::COPY_DST
        | TextureUsages::TEXTURE_BINDING;
    let atlas_size = extent(size.width / 4, size.height, size.depth_or_array_layers);
    let atlas = gpu.texture(atlas_size, TextureFormat::R32Uint, 1, storage_usage);
    // Initialize atlas with 0x80 poison so untouched bricks match `expected`.
    let poison = vec![0x80u8; expected.len()];
    gpu.queue.write_texture(
        atlas.as_image_copy(),
        &poison,
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(atlas_size.width * 4),
            rows_per_image: Some(atlas_size.height),
        },
        atlas_size,
    );
    let src_buf = gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: Some("dx12_linear_src"),
        contents: tight_staging,
        usage: BufferUsages::STORAGE,
    });
    let mut desc_bytes = Vec::with_capacity(plan.len() * 16);
    for r in plan {
        assert_eq!(u64::from(r.offset) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
        for w in [r.offset / 4, r.origin.x / 4, r.origin.y, r.origin.z] {
            desc_bytes.extend_from_slice(&w.to_le_bytes());
        }
    }
    let desc_buf = gpu.device.create_buffer_init(&util::BufferInitDescriptor {
        label: Some("dx12_linear_descs"),
        contents: &desc_bytes,
        usage: BufferUsages::STORAGE,
    });
    let shader = gpu.device.create_shader_module(ShaderModuleDescriptor {
        label: Some("brick_scatter"),
        source: ShaderSource::Wgsl(BRICK_SCATTER_WGSL.into()),
    });
    let pipe = gpu
        .device
        .create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("scatter_bricks"),
            layout: None,
            module: &shader,
            entry_point: Some("scatter_bricks"),
            compilation_options: Default::default(),
            cache: None,
        });
    let view = atlas.create_view(&Default::default());
    let group = gpu.device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipe.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: src_buf.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: desc_buf.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(&view),
            },
        ],
    });
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = commands.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 4, (plan.len() as u32) * 32);
    }
    let check = gpu.readback(&mut commands, &atlas, 0, expected.to_vec());
    gpu.verify(commands, &[check])
}

struct BrickCopy {
    offset: u32,
    origin: Origin3d,
    size: Extent3d,
}

// Emit source rectangles first. Both orientations retain X-fast local XYZ.
fn brick_plan(size: Extent3d, slots: &[u32], route: Route) -> (u32, Vec<BrickCopy>) {
    let n = slots.len() as u32;
    let count = size.height * size.depth_or_array_layers / 128;
    assert!(n > 0 && slots[n as usize - 1] < count && slots.windows(2).all(|w| w[0] < w[1]));
    let base = |s: u32| Origin3d {
        x: s % 8 * 32,
        y: if size.height == 32 { 0 } else { s / 8 * 32 },
        z: if size.height == 32 { s / 8 * 32 } else { 0 },
    };
    let mut plan = Vec::new();
    match route {
        Route::Full => {
            assert_eq!(n, count);
            (
                count * 32768,
                vec![BrickCopy {
                    offset: 0,
                    origin: Origin3d::ZERO,
                    size,
                }],
            )
        }
        Route::Runs => {
            let mut offset = 0;
            for run in slots.chunk_by(|a, b| *b == *a + 1 && b / 8 == a / 8) {
                plan.push(BrickCopy {
                    offset,
                    origin: base(run[0]),
                    size: extent(32 * run.len() as u32, 32, 32),
                });
                offset += 262144;
            }
            (offset, plan)
        }
        Route::Joined | Route::Compact => {
            // Preserve the Whole byte layout on every complete slab. Intersect
            // source slab boundaries with the destination runs in slot order.
            let mut offset = 0;
            for slab in slots.chunks(8) {
                let r = slab.len() as u32;
                let runs = slab.chunk_by(|a, b| *b == *a + 1 && b / 8 == a / 8);
                if r == 8 || matches!(route, Route::Joined) {
                    let mut lane = 0;
                    for run in runs {
                        let width = 32 * run.len() as u32;
                        plan.push(BrickCopy {
                            offset: offset + lane,
                            origin: base(run[0]),
                            size: extent(width, 32, 32),
                        });
                        lane += width;
                    }
                    offset += 262144;
                } else {
                    // Group the tail independently. For power-of-two lane counts
                    // the common divisor is the smallest low bit of a run length.
                    let k = 1 << runs.map(|run| run.len().trailing_zeros()).min().unwrap();
                    let depth = 4 * r;
                    let mut t = 0;
                    while t < 32 * r / k {
                        let z = t % 32;
                        let layers = (32 - z).min(depth - t % depth);
                        let mut origin = base(slab[(t / 32 * k) as usize]);
                        origin.z += z;
                        plan.push(BrickCopy {
                            offset: offset + (t / depth) * 32 * k + (t % depth) * 8192,
                            origin,
                            size: extent(32 * k, 32, layers),
                        });
                        t += layers;
                    }
                    offset += 32768 * r;
                }
            }
            (offset, plan)
        }
        Route::Whole | Route::Dense => {
            let depth = if matches!(route, Route::Whole) {
                32
            } else {
                4 * n
            };
            // Partition the concatenated brick Z slices at both brick and
            // lane boundaries. Each lane is a 32-byte span in a 256-byte row.
            let mut t = 0;
            while t < 32 * n {
                let lane = t / depth;
                let z = t % 32;
                let layers = (32 - z).min(depth - t % depth);
                let offset = (lane / 8 * depth + t % depth) * 8192 + lane % 8 * 32;
                let mut origin = base(slots[(t / 32) as usize]);
                origin.z += z;
                plan.push(BrickCopy {
                    offset,
                    origin,
                    size: extent(32, 32, layers),
                });
                t += layers;
            }
            ((32 * n).div_ceil(8 * depth) * depth * 8192, plan)
        }
        Route::Dx12Slab => {
            // 8-brick free-list slab coalescing: when bricks are allocated in contiguous
            // 8-brick rows (256x32x32), every slab is 262,144 B (exact 32 KiB/brick,
            // 0 B pitch waste, offset % 512 == 0). For arbitrary non-contiguous runs,
            // align each copy's exact footprint end up to 512 B so every start is 512 B aligned.
            let mut offset = 0u32;
            for run in slots.chunk_by(|a, b| *b == *a + 1 && b / 8 == a / 8) {
                let width = 32 * run.len() as u32;
                assert_eq!(u64::from(offset) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
                plan.push(BrickCopy {
                    offset,
                    origin: base(run[0]),
                    size: extent(width, 32, 32),
                });
                let footprint = (32 * 32 - 1) * 256 + width;
                offset += footprint.next_multiple_of(DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT as u32);
            }
            (offset, plan)
        }
        Route::Dx12Linear => {
            // Exact 32,768 B/brick tight linear staging layout for 1-draw/compute SSBO scatter:
            // every brick offset is k * 32,768 (exact multiple of 512 B, 0 B pitch waste!).
            let mut offset = 0u32;
            for &s in slots {
                assert_eq!(u64::from(offset) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
                plan.push(BrickCopy {
                    offset,
                    origin: base(s),
                    size: extent(32, 32, 32),
                });
                offset += 32_768;
            }
            (offset, plan)
        }
    }
}

const LAYER: u32 = 256 * 128;

/// The adopted L31 layout, a 256x128xN R8Snorm 2D array. One 32x32x32 brick fills
/// one layer as 8x4 tiles of 32x32, tile (z % 8, z / 8) for slice z. A whole layer
/// is 128 rows of exactly 256 B, so each dirty brick is one copy without padding.
fn layer_plan(slots: &[u32]) -> (u32, Vec<BrickCopy>) {
    assert!(!slots.is_empty() && slots.windows(2).all(|w| w[0] < w[1]));
    let plan: Vec<_> = (0..)
        .zip(slots)
        .map(|(i, &z)| BrickCopy {
            offset: i * LAYER,
            origin: Origin3d { x: 0, y: 0, z },
            size: extent(256, 128, 1),
        })
        .collect();
    (slots.len() as u32 * LAYER, plan)
}

fn layer_texel(x: u32, y: u32, z: u32) -> u32 {
    (z % 8 * 32 + x) + 256 * (z / 8 * 32 + y)
}

fn layers(gpu: &Gpu, count: u32, slots: &[u32]) {
    // Gpu::texture makes a volume for depth > 1. This must be a D2 array.
    let texture = gpu.device.create_texture(&TextureDescriptor {
        label: Some("L31 brick layers"),
        size: extent(256, 128, count),
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::R8Snorm,
        usage: VOLUME_USAGE,
        view_formats: &[],
    });
    let full: Vec<_> = (0..count).collect();
    let mut expected = vec![0x80; (count * LAYER) as usize];
    for (revision, slots) in [&full[..], slots].into_iter().enumerate() {
        let (bytes, plan) = layer_plan(slots);
        let mut staging = vec![0x80; bytes as usize];
        for (r, &s) in plan.iter().zip(slots) {
            for z in 0..32 {
                for y in 0..32 {
                    for x in 0..32 {
                        let texel = layer_texel(x, y, z);
                        let value = code(
                            (revision as u32 * count + s) * LAYER + z * 1024 + y * 32 + x,
                        );
                        staging[(r.offset + texel) as usize] = value;
                        expected[(s * LAYER + texel) as usize] = value;
                    }
                }
            }
        }
        let source = gpu.upload(&staging);
        let mut commands = gpu.device.create_command_encoder(&Default::default());
        for r in &plan {
            assert_eq!(u64::from(r.offset) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
            copy(&mut commands, &source, u64::from(r.offset), &texture, r.origin, r.size);
        }
        // Reads every layer back, so an unchanged neighbor must keep its bytes.
        let check = gpu.readback(&mut commands, &texture, 0, expected.clone());
        let checked = gpu.verify(commands, &[check]);
        println!(
            "PASS L31 array 256x128x{count} changed={} copies={} staging={bytes} bytes={checked}",
            slots.len(),
            plan.len()
        );
    }
}

fn bricks(gpu: &Gpu, mixed: bool) {
    for count in [24, 16] {
        for size in [extent(256, 4 * count, 32), extent(256, 32, 4 * count)] {
            let texture = gpu.texture(size, TextureFormat::R8Snorm, 1, VOLUME_USAGE);
            let full: Vec<_> = (0..count).collect();
            let sparse: Vec<_> = (0..count).filter(|s| (s + s / 8) % 2 == 0).collect();
            let mut expected = vec![0x80; count as usize * 32768];
            // Change the bytes every time so a missed write cannot inherit an
            // earlier pass's success. Each prior generation has retired.
            let mut updates: Vec<(Route, &[u32])> = vec![
                (Route::Full, full.as_slice()),
                (Route::Runs, &[11]),
                (Route::Dx12Slab, &[11]),
                (Route::Dense, &[11]),
                (Route::Runs, &[1, 2, 3]),
                (Route::Dx12Slab, &[1, 2, 3]),
                (Route::Runs, &sparse),
                (Route::Dx12Slab, &sparse),
                (Route::Dx12Linear, &sparse),
                (Route::Whole, &sparse),
                (Route::Dense, &sparse),
            ];
            if mixed {
                // Include a split in the middle of a run, a hole and an odd tail.
                let uneven = &[0, 1, 2, 3, 4, 5, 6, 8, 16, 17, 18, 19, 20, 21, 22, 23];
                let split = &[0, 1, 2, 3, 4, 8, 9, 10, 11, 12, 13, 14];
                let mut cases = vec![&uneven[..8], &split[..], &split[..11], &sparse];
                if count == 24 {
                    cases.extend([&uneven[..12], &uneven[..]]);
                }
                for slots in cases {
                    updates.extend([(Route::Joined, slots), (Route::Compact, slots)]);
                }
            }
            for (revision, (route, slots)) in updates.into_iter().enumerate() {
                let (bytes, plan) = brick_plan(size, slots, route);
                // Independent scatter of complete updated bricks, with halos.
                for &s in slots {
                    let base = s % 8 * 32 + (s / 8) * 8192 * if size.height == 32 { 32 } else { 1 };
                    for z in 0..32 {
                        for y in 0..32 {
                            let start = (base + (z * size.height + y) * 256) as usize;
                            for x in 0..32 {
                                expected[start + x] = code(
                                    (revision as u32 * 24 + s) * 32768
                                        + z * 1024
                                        + y * 32
                                        + x as u32,
                                );
                            }
                        }
                    }
                }
                // Poison the entire allocation once. Never clear the gap after
                // a row, as it may already contain another brick's bytes.
                let mut staging = vec![0x80; bytes as usize];
                if matches!(route, Route::Dx12Linear) {
                    // Tight 32 KiB/brick linear pack for 1-dispatch WebGPU-Core SSBO scatter.
                    let mut scatter_expected = vec![0x80u8; expected.len()];
                    for r in &plan {
                        let o = r.origin;
                        for dz in 0..32u32 {
                            for dy in 0..32u32 {
                                let src = (r.offset + (dz * 32 + dy) * 32) as usize;
                                let dst = (o.x + 256 * (o.y + dy + size.height * (o.z + dz))) as usize;
                                staging[src..src + 32].copy_from_slice(&expected[dst..dst + 32]);
                                scatter_expected[dst..dst + 32]
                                    .copy_from_slice(&expected[dst..dst + 32]);
                            }
                        }
                    }
                    let checked =
                        dispatch_dx12_linear_scatter(gpu, size, &plan, &staging, &scatter_expected);
                    println!(
                        "PASS L31 256x{}x{} {route:?} changed={} dispatches=1 staging={bytes} bytes={checked}",
                        size.height,
                        size.depth_or_array_layers,
                        slots.len(),
                    );
                    continue;
                }
                // Fill joined slabs with the unchanged Whole encoder. For the
                // compact route the tail is shorter and uses the new offsets.
                let original;
                let packing = if matches!(route, Route::Joined) {
                    let (reserved, whole) = brick_plan(size, slots, Route::Whole);
                    assert_eq!(reserved, bytes);
                    original = whole;
                    &original
                } else {
                    &plan
                };
                for r in packing {
                    let o = r.origin;
                    for dz in 0..r.size.depth_or_array_layers {
                        for dy in 0..r.size.height {
                            let src = (r.offset + 256 * (dz * r.size.height + dy)) as usize;
                            let dst = (o.x + 256 * (o.y + dy + size.height * (o.z + dz))) as usize;
                            let n = r.size.width as usize;
                            assert!(staging[src..src + n].iter().all(|&b| b == 0x80));
                            staging[src..src + n].copy_from_slice(&expected[dst..dst + n]);
                        }
                    }
                }
                assert_eq!(
                    staging.iter().filter(|&&v| v != 0x80).count(),
                    slots.len() * 32768
                );
                let mut commands = gpu.device.create_command_encoder(&Default::default());
                let source = gpu.upload(&staging);
                for r in &plan {
                    copy(
                        &mut commands,
                        &source,
                        u64::from(r.offset),
                        &texture,
                        r.origin,
                        r.size,
                    );
                }
                let check = gpu.readback(&mut commands, &texture, 0, expected.clone());
                let checked = gpu.verify(commands, &[check]);
                println!(
                    "PASS L31 256x{}x{} {route:?} changed={} copies={} staging={bytes} bytes={checked}",
                    size.height,
                    size.depth_or_array_layers,
                    slots.len(),
                    plan.len()
                );
            }
        }
    }
}

#[test]
#[ignore = "requires a Metal adapter"]
fn mixed_brick_readback() {
    let gpu = open(Features::empty(), &[(TextureFormat::R8Snorm, VOLUME_USAGE)])
        .expect("Metal required for the mixed brick readback");
    bricks(&gpu, true);
}

#[test]
fn mixed_brick_masks() {
    // Exhaust both orientations of every partial MH mask. Each 32x32
    // column at a Z slice is one bit, with independent source/dest ledgers.
    for size in [extent(256, 64, 32), extent(256, 32, 64)] {
        let mut totals = [0; 3];
        for mask in 1..u16::MAX {
            let slots: Vec<u32> = (0..16).filter(|s| mask & (1 << s) != 0).collect();
            let n = slots.len() as u32;
            let runs = slots.chunk_by(|a, b| *b == *a + 1 && b / 8 == a / 8);
            let k = [8, 4, 2, 1]
                .into_iter()
                .find(|k| runs.clone().all(|r| (r.len() as u32).is_multiple_of(*k)))
                .unwrap();
            let old = (n + 8 - (1 << n.trailing_zeros().min(3))) / k;
            for route in [Route::Joined, Route::Compact] {
                let (bytes, rows) = brick_plan(size, &slots, route);
                let compact = matches!(route, Route::Compact);
                assert_eq!(
                    bytes,
                    32768 * if compact { n } else { n.next_multiple_of(8) }
                );
                let mut source = [0u8; 64];
                let mut dest = [0u32; 16];
                for r in &rows {
                    assert_eq!(r.offset % 8192 / 256, 0);
                    assert_eq!(r.offset % 32, 0);
                    assert_eq!(r.size.height, 32);
                    let w = r.size.width;
                    assert_eq!(w % 32, 0);
                    assert_eq!(r.origin.x % 32, 0);
                    assert_eq!(r.origin.y % 32, 0);
                    assert!(r.origin.y + 32 <= size.height);
                    assert!(r.offset % 256 + w <= 256 && r.origin.x + w <= 256);
                    let bits = ((1u16 << (w / 32)) - 1) as u8;
                    let lane = bits << (r.offset % 256 / 32);
                    let start = r.offset / 8192;
                    let depth = r.size.depth_or_array_layers;
                    assert!(r.origin.z + depth <= size.depth_or_array_layers);
                    assert!(r.origin.z % 32 + depth <= 32);
                    assert!(start + depth <= bytes / 8192);
                    for row in &mut source[start as usize..(start + depth) as usize] {
                        assert_eq!(*row & lane, 0);
                        *row |= lane;
                    }
                    let s = (r.origin.y / 32 + r.origin.z / 32) * 8 + r.origin.x / 32;
                    let bits = (u32::MAX >> (32 - depth)) << (r.origin.z % 32);
                    for brick in &mut dest[s as usize..(s + w / 32) as usize] {
                        assert_eq!(*brick & bits, 0);
                        *brick |= bits;
                    }
                }
                for (s, covered) in dest.iter().enumerate() {
                    assert_eq!(*covered, if mask & (1 << s) != 0 { u32::MAX } else { 0 });
                }
                assert_eq!(source.iter().map(|r| r.count_ones()).sum::<u32>(), n * 32);
                if compact {
                    let calls = rows.len() as u32;
                    assert!(calls <= old);
                    totals[0] += u32::from(calls < old);
                    totals[1] += old;
                    totals[2] += calls;
                }
            }
        }
        assert_eq!(totals, [38966, 858656, 691107]);
    }
}

#[test]
fn scatter_exactly_covers_dirty_texels() {
    use std::collections::HashSet;
    for (shape, payload) in [
        (Layout::Packed, 1536),
        (Layout::Vertical, 768),
        (Layout::Transposed, 1536),
        (Layout::SingleX, 768),
        (Layout::Climb, 1536),
        (Layout::Desktop, 18432),
        (Layout::Alternate, 18432),
    ] {
        let size = shape.dimensions();
        let (width, runs) = shape.runs();
        let mut covered = HashSet::new();
        for run in runs {
            for i in 0..width {
                assert!(covered.insert((run.x + i, run.y, run.z)));
            }
        }
        assert_eq!(covered.len() * 8, payload);
        for z in 0..size.depth_or_array_layers {
            for y in 0..size.height {
                for x in 0..size.width {
                    assert_eq!(covered.remove(&(x, y, z)), shape.dirty(x, y, z));
                }
            }
        }
        assert!(covered.is_empty());
    }
}

#[test]
fn lane_ranges_are_disjoint_and_end_at_the_last_payload() {
    for (layout, copies, spans) in [
        (Layout::Alternate, 4, vec![16_384, 2_048]),
        (Layout::Transposed, 8, vec![1_984]),
        (Layout::SingleX, 8, vec![960]),
        (Layout::Climb, 64, vec![1_536]),
    ] {
        let (width, runs) = layout.runs();
        let batches = plan(layout, Mode::Lanes, 256, width, &runs);
        assert_eq!(
            batches.iter().map(|b| b.regions.len()).sum::<usize>(),
            copies
        );
        assert_eq!(
            batches.iter().map(|b| b.bytes.len()).collect::<Vec<_>>(),
            spans
        );
        let mut used = 0;
        for batch in batches {
            let mut touched = vec![false; batch.bytes.len()];
            for region in batch.regions {
                for row in 0..(batch.size.height * batch.size.depth_or_array_layers) as usize {
                    let start = region.offset + 256 * row;
                    for byte in &mut touched[start..start + width as usize * 4] {
                        assert!(!*byte);
                        *byte = true;
                        used += 1;
                    }
                }
            }
            assert_eq!(touched.last(), Some(&true));
        }
        assert_eq!(used, runs.len() * width as usize * 8);
    }
}

#[test]
fn dense_slices_cover_exact_bricks_for_each_sparse_count() {
    for count in [16, 24] {
        for size in [extent(256, 4 * count, 32), extent(256, 32, 4 * count)] {
            for n in 1..count {
                let slots: Vec<_> = (count - n..count).collect();
                let (bytes, regions) = brick_plan(size, &slots, Route::Dense);
                assert_eq!(bytes, 32768 * n);
                let gcd = 1u32 << n.trailing_zeros().min(3);
                assert_eq!(regions.len() as u32, n + 8 - gcd);
                let mut t = 0;
                for r in regions {
                    assert_eq!(r.size.width, 32);
                    assert_eq!(r.size.height, 32);
                    for dz in 0..r.size.depth_or_array_layers {
                        let z = r.origin.z + dz;
                        let band = r.origin.y / 32 + z / 32;
                        assert_eq!(band * 8 + r.origin.x / 32, slots[(t / 32) as usize]);
                        assert_eq!(z % 32, t % 32);
                        let offset = r.offset + dz * 8192;
                        assert_eq!(offset % 256, t / (4 * n) * 32);
                        assert_eq!(offset / 8192, t % (4 * n));
                        assert!(offset + 31 * 256 + 32 <= bytes);
                        t += 1;
                    }
                }
                assert_eq!(t, 32 * n);
            }
        }
    }
}

#[test]
fn array_layers_reach_the_staging_floor_for_every_mh_mask() {
    let mut seen = vec![false; LAYER as usize];
    for z in 0..32 {
        for y in 0..32 {
            for x in 0..32 {
                assert!(!std::mem::replace(&mut seen[layer_texel(x, y, z) as usize], true));
            }
        }
    }
    assert!(seen.into_iter().all(|s| s));
    for mask in 1..=u16::MAX {
        let slots: Vec<u32> = (0..16).filter(|s| mask & (1 << s) != 0).collect();
        let (bytes, plan) = layer_plan(&slots);
        assert_eq!(bytes, 32_768 * mask.count_ones());
        for (i, (r, &s)) in plan.iter().zip(&slots).enumerate() {
            assert_eq!((r.offset, r.origin.z), (i as u32 * 32_768, s));
        }
    }
    // Twelve sparse bricks against one 256x32x32 slab per run in the 3D atlas.
    let sparse: Vec<u32> = (0..24).filter(|s| (s + s / 8) % 2 == 0).collect();
    let (old, _) = brick_plan(extent(256, 96, 32), &sparse, Route::Runs);
    let (new, plan) = layer_plan(&sparse);
    assert_eq!((old, new, plan.len()), (3_145_728, 393_216, 12));
    assert_eq!(8 * new, old); // 87.5% less staging.
}

#[test]
fn dx12_512b_alignment_all_masks() {
    for size in [extent(256, 64, 32), extent(256, 32, 64)] {
        for mask in 1..=u16::MAX {
            let slots: Vec<u32> = (0..16).filter(|s| mask & (1 << s) != 0).collect();
            let n = slots.len() as u32;
            // 1. Verify Route::Dx12Linear achieves exact 32 KiB/brick tight floor (e.g. 384 KiB for 12 sparse)
            //    with 100% 512 B placement alignment and zero pitch waste!
            let (lin_bytes, lin_copies) = brick_plan(size, &slots, Route::Dx12Linear);
            assert_eq!(lin_bytes, 32_768 * n);
            assert_eq!(u64::from(lin_bytes) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
            for r in &lin_copies {
                assert_eq!(u64::from(r.offset) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
                assert!(r.offset + 32_768 <= lin_bytes);
            }
            // 2. Verify Route::Dx12Slab maintains 100% 512 B alignment across all 65,535 masks
            //    and achieves 0 B waste (32 KiB/brick) on contiguous 8-brick free-list slabs.
            let (bytes, copies) = brick_plan(size, &slots, Route::Dx12Slab);
            assert_eq!(u64::from(bytes) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
            let mut dest = [0u32; 16];
            for r in &copies {
                assert_eq!(u64::from(r.offset) % DX12_TEXTURE_DATA_PLACEMENT_ALIGNMENT, 0);
                let footprint_end = r.offset + (32 * 32 - 1) * 256 + r.size.width;
                assert!(footprint_end <= bytes);
                let s = (r.origin.y / 32 + r.origin.z / 32) * 8 + r.origin.x / 32;
                let count = r.size.width / 32;
                for brick in &mut dest[s as usize..(s + count) as usize] {
                    assert_eq!(*brick, 0);
                    *brick = u32::MAX;
                }
            }
            for (s, covered) in dest.iter().enumerate() {
                assert_eq!(*covered, if mask & (1 << s) != 0 { u32::MAX } else { 0 });
            }
        }
        // Check 12-brick sparse vs 12-brick free-list coalesced slab explicitly.
        let sparse12: Vec<u32> = (0..16).filter(|s| (s + s / 8) % 2 == 0).collect();
        let (lin_sparse, _) = brick_plan(size, &sparse12, Route::Dx12Linear);
        assert_eq!(lin_sparse, 8 * 32_768); // 256 KiB for 8 sparse bricks in 16-brick atlas
        let coalesced8: Vec<u32> = (0..8).collect();
        let (slab_bytes, slab_copies) = brick_plan(size, &coalesced8, Route::Dx12Slab);
        assert_eq!((slab_bytes, slab_copies.len()), (262_144, 1)); // exact 32 KiB/brick, 1 copy!
    }
    // Verify 12 sparse bricks in a 24-brick atlas: -87.5% staging & 1 dispatch (-91.7% cmds)
    // plus CPU oracle parity for the BRICK_SCATTER_WGSL 32 KiB/brick scatter kernel.
    let size24 = extent(256, 96, 32);
    let sparse12: Vec<u32> = (0..24).filter(|s| (s + s / 8) % 2 == 0).collect();
    assert_eq!(sparse12.len(), 12);
    let (runs_bytes, runs_copies) = brick_plan(size24, &sparse12, Route::Runs);
    let (lin_bytes, lin_plan) = brick_plan(size24, &sparse12, Route::Dx12Linear);
    assert_eq!((runs_bytes, runs_copies.len()), (3_145_728, 12));
    assert_eq!((lin_bytes, lin_plan.len()), (393_216, 12));
    let staging_cut_pct = (1.0 - f64::from(lin_bytes) / f64::from(runs_bytes)) * 100.0;
    assert!((staging_cut_pct - 87.5).abs() < 1e-6);
    // Simulate BRICK_SCATTER_WGSL CPU oracle on all 12 sparse bricks and verify exact byte parity.
    let mut expected = vec![0x80u8; 24 * 32_768];
    let mut staging = vec![0u8; lin_bytes as usize];
    for (idx, r) in lin_plan.iter().enumerate() {
        let o = r.origin;
        for dz in 0..32u32 {
            for dy in 0..32u32 {
                let src = (r.offset + (dz * 32 + dy) * 32) as usize;
                let dst = (o.x + 256 * (o.y + dy + size24.height * (o.z + dz))) as usize;
                for dx in 0..32u32 {
                    let b = code((idx as u32) * 32_768 + dz * 1024 + dy * 32 + dx);
                    staging[src + dx as usize] = b;
                    expected[dst + dx as usize] = b;
                }
            }
        }
    }
    let mut scattered = vec![0x80u8; 24 * 32_768];
    for r in &lin_plan {
        let src_word_offset = (r.offset / 4) as usize;
        let dst_x_word = (r.origin.x / 4) as usize;
        for lz in 0..32usize {
            for ly in 0..32usize {
                for lx in 0..8usize {
                    let woff = (src_word_offset + (lz * 32 + ly) * 8 + lx) * 4;
                    let doff = (dst_x_word + lx) * 4
                        + 256 * (r.origin.y as usize + ly + size24.height as usize * (r.origin.z as usize + lz));
                    scattered[doff..doff + 4].copy_from_slice(&staging[woff..woff + 4]);
                }
            }
        }
    }
    assert!(scattered == expected);
    assert!(BRICK_SCATTER_WGSL.contains("texture_storage_3d<r32uint, write>"));
}
