//! Optional wgpu 30.0.2 Metal readback. No Cargo project, file I/O or engine.
#![forbid(unsafe_code)]
mod raster;
mod shutter;
mod timing;

use pollster::block_on;
use std::{sync::mpsc, time::Duration};
use wgpu::{self as w, BufferUsages as B, util::DeviceExt};

const W: usize = 130;
const H: usize = 127;
const LANES: usize = 4 * W * H;
const PLANE: u64 = (LANES * 4) as u64;
const TX: usize = W.div_ceil(16);
const TY: usize = H.div_ceil(16);
const TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Native,
    Divide,
    Product,
    Pair,
    PairProduct,
    Raw,
}

impl Mode {
    fn params(self, first: u32, end: u32, dense: bool) -> Vec<u8> {
        assert!(first < end && end <= 16);
        let code = match self {
            Self::Native => 0,
            Self::Divide | Self::Product => 1,
            Self::Pair | Self::PairProduct => 2,
            Self::Raw => 3,
        };
        let coefficient = match self {
            Self::Product | Self::PairProduct => shutter::coefficient(end),
            _ => 0,
        };
        words(&[first, end, code, ((dense as u32) << 31) | coefficient])
    }
}

struct Probe {
    d: w::Device,
    q: w::Queue,
    pipeline: w::ComputePipeline,
    group: w::BindGroup,
    params: w::Buffer,
    masks: w::Buffer,
    sums: w::Buffer,
    means: w::Buffer,
    readback: w::Buffer,
}

fn words(data: &[u32]) -> Vec<u8> {
    data.iter().flat_map(|v| v.to_le_bytes()).collect()
}

impl Probe {
    fn new(rows: &[[u16; 16]], masks: &[u32], timing: bool) -> Self {
        let instance = w::Instance::new(w::InstanceDescriptor {
            backends: w::Backends::METAL,
            ..w::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = block_on(instance.request_adapter(&Default::default())).unwrap_or_else(|e| {
            eprintln!("UNVERIFIED Metal adapter unavailable: {e}");
            std::process::exit(2);
        });
        let info = adapter.get_info();
        println!("{} {:?} {}x{} WG 16x8", info.name, info.backend, W, H);
        let (d, q) = block_on(adapter.request_device(&w::DeviceDescriptor {
            required_features: if timing {
                w::Features::TIMESTAMP_QUERY
            } else {
                w::Features::empty()
            },
            ..Default::default()
        }))
        .unwrap();
        let shader = d.create_shader_module(w::ShaderModuleDescriptor {
            label: Some("shutter"),
            source: w::ShaderSource::Wgsl(include_str!("shutter.wgsl").into()),
        });
        let pipeline = d.create_compute_pipeline(&w::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &shader,
            entry_point: Some("shutter"),
            compilation_options: Default::default(),
            cache: None,
        });
        let size = w::Extent3d {
            width: W as u32,
            height: H as u32,
            depth_or_array_layers: 16,
        };
        let image = d.create_texture(&w::TextureDescriptor {
            label: None,
            size,
            dimension: w::TextureDimension::D2,
            format: w::TextureFormat::Rgba16Float,
            mip_level_count: 1,
            sample_count: 1,
            usage: w::TextureUsages::TEXTURE_BINDING | w::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let data: Vec<_> = (0..16)
            .flat_map(|j| rows.iter().flat_map(move |r| r[j].to_le_bytes()))
            .collect();
        q.write_texture(
            image.as_image_copy(),
            &data,
            w::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some((8 * W) as u32),
                rows_per_image: Some(H as u32),
            },
            size,
        );
        let view = image.create_view(&Default::default());
        let alloc = |size, usage| {
            d.create_buffer(&w::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let params = alloc(16, B::UNIFORM | B::COPY_DST);
        let masks = d.create_buffer_init(&w::util::BufferInitDescriptor {
            label: None,
            contents: &words(masks),
            usage: B::STORAGE | B::COPY_DST,
        });
        let sums = alloc(PLANE, B::STORAGE | B::COPY_SRC);
        let means = alloc(PLANE, B::STORAGE | B::COPY_SRC);
        let readback = alloc(PLANE * 2, B::COPY_DST | B::MAP_READ);
        let entries = [
            params.as_entire_binding(),
            w::BindingResource::TextureView(&view),
            sums.as_entire_binding(),
            means.as_entire_binding(),
            masks.as_entire_binding(),
        ];
        let group = d.create_bind_group(&w::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries
                .into_iter()
                .enumerate()
                .map(|(i, resource)| w::BindGroupEntry {
                    binding: i as u32,
                    resource,
                })
                .collect::<Vec<_>>(),
        });
        Self {
            d,
            q,
            pipeline,
            group,
            params,
            masks,
            sums,
            means,
            readback,
        }
    }

    fn dispatch(&self, mode: Mode, first: u32, end: u32, dense: bool) -> Vec<u32> {
        self.q
            .write_buffer(&self.params, 0, &mode.params(first, end, dense));
        let mut encoder = self.d.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups(TX as u32, TY as u32, 1);
        }
        encoder.copy_buffer_to_buffer(&self.sums, 0, &self.readback, 0, PLANE);
        encoder.copy_buffer_to_buffer(&self.means, 0, &self.readback, PLANE, PLANE);
        self.q.submit([encoder.finish()]);
        self.readback()
    }

    fn readback(&self) -> Vec<u32> {
        let (tx, rx) = mpsc::channel();
        self.readback
            .map_async(w::MapMode::Read, .., move |ok| tx.send(ok).unwrap());
        self.d
            .poll(w::PollType::Wait {
                submission_index: None,
                timeout: Some(TIMEOUT),
            })
            .unwrap();
        rx.recv_timeout(TIMEOUT).unwrap().unwrap();
        let result = self
            .readback
            .get_mapped_range(..)
            .unwrap()
            .chunks_exact(4)
            .map(|v| u32::from_le_bytes(v.try_into().unwrap()))
            .collect();
        self.readback.unmap();
        result
    }
}

fn main() {
    let rows: Vec<_> = (0..LANES).map(shutter::fixture).collect();
    // Check every raw word before texture upload, and every u32 CPU result
    // against the independent CPU f32 oracle. No NaN arithmetic on the device.
    let oracle: Vec<_> = rows.iter().map(|row| shutter::verify(row)).collect();
    let mut masks = [1 << 15; TX * TY];
    let tile = |i: usize| (i / W / 16) * TX + (i % W / 16);
    for (i, row) in rows.iter().enumerate() {
        for j in 0..15 {
            if row[j] != row[j + 1] {
                masks[tile(i / 4)] |= 1 << j;
            }
        }
    }
    let timed = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--timing" => true,
        _ => panic!("usage: probe [--timing]"),
    };
    let gpu = Probe::new(&rows, &masks, timed);
    let loads: u32 = (0..W * H).map(|i| masks[tile(i)].count_ones()).sum();
    let raw = gpu.dispatch(Mode::Raw, 0, 1, true);
    let lost = (0..LANES)
        .filter(|&i| raw[i] != shutter::half(rows[i][0]).unwrap().to_bits())
        .count();
    println!(
        "transport {lost}/{LANES} mismatches, RGBA loads at 16 taps {} -> {loads}",
        W * H * 16
    );
    let mut failures = lost;
    for mode in [
        Mode::Native,
        Mode::Divide,
        Mode::Product,
        Mode::Pair,
        Mode::PairProduct,
    ] {
        for plan in ["dense", "runs", "split"] {
            let mut sums = 0;
            let mut means = [0; 16];
            let mut division = 0;
            let mut canary = [0; 2];
            for j in 0..16 {
                let first = if plan == "split" { j } else { 0 };
                let data = gpu.dispatch(mode, first as u32, (j + 1) as u32, plan == "dense");
                for i in 0..LANES {
                    let (sum, mean) = (data[i], data[LANES + i]);
                    let [s, m] = oracle[i][j];
                    sums += usize::from(sum != s);
                    means[j] += usize::from(mean != m);
                    division +=
                        usize::from((f32::from_bits(sum) / (j + 1) as f32).to_bits() != mean);
                }
                if j == 2 {
                    canary[0] = data[LANES + shutter::FINITE + 2];
                }
                if j == 15 {
                    canary[1] = data[shutter::FINITE];
                }
            }
            println!(
                "{mode:?} {plan}: sum {sums} divide {division} mean {means:?} canary {canary:x?}"
            );
            // Native division and native summation are controls under test.
            if mode != Mode::Native {
                failures += division;
            }
            if matches!(mode, Mode::Pair | Mode::PairProduct) {
                failures += sums + means.iter().sum::<usize>();
            }
        }
    }
    if timed && failures == 0 {
        timing::measure(&gpu);
    }
    // Deliberately invalidate change masks. Replay dense from the same
    // materialized bytes with first=0. A stale sum cannot survive replay.
    gpu.q
        .write_buffer(&gpu.masks, 0, &words(&[1 << 15; TX * TY]));
    for dense in [false, true] {
        let data = gpu.dispatch(Mode::Pair, 0, 16, dense);
        let bad = (0..LANES)
            .filter(|&i| [data[i], data[LANES + i]] != oracle[i][15])
            .count();
        println!("stale mask dense={dense}: {bad}/{LANES} channels differ");
        assert_eq!(bad == 0, dense);
    }
    raster::check(&gpu);
    assert_eq!(failures, 0, "transport or integer arithmetic failed");
}
