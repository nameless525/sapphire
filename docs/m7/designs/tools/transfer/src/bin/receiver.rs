//! BI5b receiver. Compare f64 prefixes rounded once to f32, or --chain a
//! dense GPU march, against independent back-to-front integration.
#![forbid(unsafe_code)]

use m7_transfer_probe::{Gpu, extent, open};
use std::process::ExitCode;
use wgpu::{util::DeviceExt, *};

#[path = "receiver/chain.rs"]
mod chain;

const W: usize = 128;
const H: usize = 72;
const USAGE: TextureUsages = TextureUsages::TEXTURE_BINDING.union(TextureUsages::COPY_DST);
const EDGE: TextureFormat = TextureFormat::Rgba32Float;
const PLANE: TextureFormat = TextureFormat::R32Float;
const DEPTHS: [f64; 8] = [0., 0.125, 1., 4., 1. / 67108864., 1. / 2048., 120., 496.];

fn cell(x: usize, y: usize, z: usize) -> (f64, [f64; 3]) {
    // First 2x2 footprint matches test_m7_fog_receiver.py. Keep varying
    // depths in the interior to exercise tile transitions beyond edge 7.
    let tau = if x < 8 && y < 2 && z == 0 {
        DEPTHS[(x + 2 * y) % 8]
    } else {
        [0., 1. / 67108864., 1. / 2048., 0.01, 0.125, 0.25][(x + 3 * y + z) % 6]
    } as f32 as f64;
    // Identical signed sources give indistinguishable RGBA32F (delta,T)
    // endpoints at 120 and 496. Limit shadows to keep analytic scatter valid.
    if tau >= 120. {
        return (tau, [1., -1. / 65536., 0.25]);
    }
    (
        tau,
        [1., -(0.01 / tau.max(0.02)), (x + 2 * y + z) as f64 / 512.],
    )
}

fn address(x: usize, y: usize, z: usize, cols: usize) -> usize {
    (y + H * (z / cols)) * W * cols + x + W * (z % cols)
}

fn upload(gpu: &Gpu, format: TextureFormat, cols: usize, data: &[u8]) -> TextureView {
    let width = (W * cols) as u32;
    let pitch = width * format.block_copy_size(None).unwrap();
    let size = extent(width, data.len() as u32 / pitch, 1);
    let texture = gpu.texture(size, format, 1, USAGE);
    gpu.queue.write_texture(
        texture.as_image_copy(),
        data,
        TexelCopyBufferLayout {
            bytes_per_row: Some(pitch),
            ..Default::default()
        },
        size,
    );
    texture.create_view(&Default::default())
}

fn atlases(gpu: &Gpu) -> [TextureView; 3] {
    let mut alpha = vec![[0f32; 4]; W * H * 49];
    let mut conventional = alpha.clone();
    let mut plane = vec![0f32; W * H * 48];
    for y in 0..H {
        for x in 0..W {
            let mut rgb = [0.; 3];
            let mut t = 1.;
            conventional[address(x, y, 0, 7)][3] = 1.;
            for z in 0..48 {
                let (tau, s) = cell(x, y, z);
                for k in 0..3 {
                    rgb[k] -= t * (-tau).exp_m1() * s[k];
                }
                t *= (-tau).exp();
                let i = address(x, y, z + 1, 7);
                let [r, g, b] = rgb.map(|v| v as f32);
                alpha[i] = [r, g, b, tau as f32];
                conventional[i] = [r, g, b, t as f32];
                plane[address(x, y, z, 4)] = tau as f32;
            }
        }
    }
    let (a, b) = (address(6, 0, 1, 7), address(7, 0, 1, 7));
    assert_eq!(conventional[a], conventional[b]);
    assert_eq!([alpha[a][3], alpha[b][3]], [120., 496.]);
    let bytes = |v: &[f32]| v.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<_>>();
    println!(
        "RGBA32F=896x504 R32F=512x864 logical_bytes alpha={} separate={} saved={}",
        alpha.len() * 16,
        conventional.len() * 16 + plane.len() * 4,
        plane.len() * 4
    );
    println!("four_tap_logical_loads alpha=8/128B separate=12/144B");
    println!("tau=120,496 common_delta_T={:?}", conventional[a]);
    [
        upload(gpu, EDGE, 7, &bytes(alpha.as_flattened())),
        upload(gpu, EDGE, 7, &bytes(conventional.as_flattened())),
        upload(gpu, PLANE, 4, &bytes(&plane)),
    ]
}

type Sample = fn(usize, usize, usize) -> (f64, [f64; 3]);

fn tap(v: f32, offset: usize, size: usize) -> (usize, f64) {
    let base = v.floor() + offset as f32;
    (
        base.clamp(0., (size - 1) as f32) as usize,
        1. - (v - base).abs() as f64,
    )
}

fn reference([x, y, slice, u]: [f32; 4], sample: Sample) -> [f64; 12] {
    let mut out = [0.; 12];
    let t = (-0.025 * (slice as f64 + u as f64)).exp();
    let z = (slice.max(0.) as usize).min(47);
    let u = if slice >= 48. {
        1.
    } else {
        (u as f64).clamp(0., 1.)
    };
    for i in 0..4 {
        let (a, wx) = tap(x, i % 2, W);
        let (b, wy) = tap(y, i / 2, H);
        if wx * wy == 0. {
            continue;
        }
        let (tau, source) = sample(a, b, z);
        let mass = -(-tau * u).exp_m1();
        out[i] = if tau == 0. {
            u
        } else {
            mass / -(-tau).exp_m1()
        };
        let mut rgb = source.map(|v| mass * v);
        for j in (0..z).rev() {
            let (tau, s) = sample(a, b, j);
            for k in 0..3 {
                rgb[k] = (-tau).exp() * rgb[k] - (-tau).exp_m1() * s[k];
            }
        }
        for k in 0..3 {
            out[4 + k] += wx * wy * rgb[k];
        }
    }
    out[7] = 1.;
    for k in 0..3 {
        out[8 + k] = 1. - 0.5 * t + out[4 + k];
    }
    out[11] = t;
    out
}

fn encode(
    gpu: &Gpu,
    commands: &mut CommandEncoder,
    queries: &[[f32; 4]],
    edges: &TextureView,
    plane: Option<&TextureView>,
) -> Buffer {
    let device = &gpu.device;
    let name = if plane.is_some() { "separate" } else { "alpha" };
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some(name),
        source: ShaderSource::Wgsl(include_str!("receiver.wgsl").into()),
    });
    let input = device.create_buffer_init(&util::BufferInitDescriptor {
        label: None,
        usage: BufferUsages::STORAGE,
        contents: &queries
            .as_flattened()
            .iter()
            .flat_map(|f| f.to_le_bytes())
            .collect::<Vec<_>>(),
    });
    let size = queries.len() * 48;
    let output = device.create_buffer(&BufferDescriptor {
        label: None,
        size: size as u64,
        mapped_at_creation: false,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
    });
    let mut resources = vec![
        input.as_entire_binding(),
        output.as_entire_binding(),
        BindingResource::TextureView(edges),
    ];
    if let Some(view) = plane {
        resources.push(BindingResource::TextureView(view));
    }
    let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
        label: Some(name),
        entries: &(0..resources.len() as u32)
            .map(|binding| BindGroupLayoutEntry {
                binding,
                visibility: ShaderStages::COMPUTE,
                count: None,
                ty: if binding < 2 {
                    BindingType::Buffer {
                        ty: BufferBindingType::Storage {
                            read_only: binding == 0,
                        },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    }
                } else {
                    BindingType::Texture {
                        sample_type: TextureSampleType::Float { filterable: false },
                        view_dimension: TextureViewDimension::D2,
                        multisampled: false,
                    }
                },
            })
            .collect::<Vec<_>>(),
    });
    let group = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &resources
            .into_iter()
            .enumerate()
            .map(|(i, resource)| BindGroupEntry {
                binding: i as u32,
                resource,
            })
            .collect::<Vec<_>>(),
    });
    let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: Some(name),
        layout: Some(&pipeline_layout),
        module: &shader,
        entry_point: Some(name),
        compilation_options: Default::default(),
        cache: None,
    });
    {
        let mut pass = commands.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((queries.len() as u32).div_ceil(64), 1, 1);
    }
    output
}

fn run(
    gpu: &Gpu,
    queries: &[[f32; 4]],
    edges: &TextureView,
    plane: Option<&TextureView>,
) -> Vec<u8> {
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    let output = encode(gpu, &mut commands, queries, edges, plane);
    let check = gpu.read_buffer(&mut commands, &output, vec![0; output.size() as usize]);
    let mut bytes = Vec::new();
    gpu.compare_rows(commands, &[check], |_, _, row, _| {
        bytes.extend_from_slice(row)
    });
    bytes
}

fn main() -> ExitCode {
    match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [flag] if flag == "--chain" => return chain::run(),
        [] => {}
        _ => {
            eprintln!("usage: receiver [--chain]");
            return ExitCode::FAILURE;
        }
    }
    let gpu = match open(Features::empty(), &[(EDGE, USAGE), (PLANE, USAGE)]) {
        Ok(gpu) => gpu,
        Err(skip) => return skip,
    };
    let [alpha, conventional, plane] = atlases(&gpu);
    let mut queries = Vec::new();
    for z in 0..48 {
        for u in [0., 1. / 128., 0.25, 0.5, 0.99, 1.] {
            for (x, y) in [
                (0.25, 0.5),
                (-0.5, -0.5),
                (127.5, 71.5),
                (-0.25, 45.5),
                (89.75, 71.25),
                (33.25, 27.75),
            ] {
                queries.push([x, y, z as f32, u]);
            }
            for x in 0..8 {
                queries.push([x as f32, 0., z as f32, u]);
            }
        }
    }
    // 180 m receiver. The last atlas slice must be complete even at an
    // integer boundary where the receiver's own fraction resets to zero.
    queries.push([0.25, 0.5, 72., 0.]);
    let a = run(&gpu, &queries, &alpha, None);
    let b = run(&gpu, &queries, &conventional, Some(&plane));
    assert_eq!(a.len(), queries.len() * 48);
    assert!(a == b, "receiver readbacks differ");
    let mut peak = [0f64; 3];
    let mut relative = 0f64;
    for (&q, row) in queries.iter().zip(a.as_chunks::<48>().0) {
        let exact = reference(q, cell);
        assert!(exact[4..7].iter().all(|d| 1. - exact[11] + d >= 0.));
        for (k, &bits) in row.as_chunks::<4>().0.iter().enumerate() {
            let v = f32::from_le_bytes(bits) as f64;
            let err = (v - exact[k]).abs();
            assert!(err < 1e-6, "{q:?} channel {k} {v} vs {}", exact[k]);
            peak[k / 4] = peak[k / 4].max(err);
            if (4..7).contains(&k) {
                if exact[k] == 0. {
                    assert_eq!(v, 0.);
                } else {
                    relative = relative.max(err / exact[k].abs());
                }
            }
            if k == 4
                && (q == [0.25, 0.5, 0., 0.5]
                    || q == [6., 0., 0., 1. / 128.]
                    || q == [7., 0., 0., 1. / 128.])
            {
                println!("  xyzu={q:?} red={v:.10} f64={:.10}", exact[k]);
            }
        }
    }
    assert!(relative < 0.00005);
    println!(
        "PASS queries={} slices=48 identical_bytes={} peak_abs_ratio_delta_resolved={peak:.10?} peak_relative_delta_pct={:.9}",
        queries.len(),
        a.len(),
        100. * relative
    );
    ExitCode::SUCCESS
}
