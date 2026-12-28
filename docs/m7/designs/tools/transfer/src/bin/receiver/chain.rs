//! --chain records dense_tau and alpha in one command buffer. The atlas
//! carries the correction and slice depth, never proof of receiver coverage.
use super::*;

const N: usize = 16;
const USAGES: TextureUsages = USAGE
    .union(TextureUsages::STORAGE_BINDING)
    .union(TextureUsages::COPY_SRC);
const LIMITS: [usize; N] = [48, 48, 48, 48, 48, 48, 1, 1, 48, 1, 3, 1, 3, 0, 47, 48];

fn index(x: usize, y: usize) -> usize {
    (x + y * (W + 1)) % N
}

fn fault(i: usize) -> u32 {
    match i {
        10 => 1,
        12 => 3,
        _ => 0,
    }
}

fn fixture(i: usize, z: usize) -> (f64, [f64; 3]) {
    match (i, z) {
        (8, _) => (0.125, [0.; 3]),      // neutral with nonzero extinction
        (10, 2) => (497., [1., 0., 0.]), // late rejection must invalidate earlier edges
        (11, 0) => (4., [0., -1., 0.]),  // incompatible with the analytic base
        (12, 2) => (1., [250000., 0., 0.]),
        _ => {
            let (tau, s) = cell(i, 0, z);
            (tau, s.map(|v| v as f32 as f64))
        }
    }
}

fn sample(x: usize, y: usize, z: usize) -> (f64, [f64; 3]) {
    let i = index(x, y);
    if fault(i) != 0 || z >= LIMITS[i] {
        (0., [0.; 3])
    } else {
        fixture(i, z)
    }
}

// Ray and Sample layout in fog.wgsl. Visibility zero subtracts L from J.
fn inputs() -> Vec<u8> {
    let mut bytes = Vec::new();
    for (i, &limit) in LIMITS.iter().enumerate() {
        bytes.extend((limit as u32).to_le_bytes());
        bytes.extend([0; 12]);
        for z in 0..48 {
            let (tau, [r, g, b]) = if z < limit {
                fixture(i, z)
            } else {
                (-1., [0.; 3])
            };
            for v in [
                0., 0., 0., tau, 0., -g, 0., 0., r, 0., b, 0., 1., 0., 0., 0.,
            ] {
                bytes.extend((v as f32).to_le_bytes());
            }
        }
    }
    bytes
}

fn produce(gpu: &Gpu, commands: &mut CommandEncoder, atlas: &TextureView) -> Buffer {
    let device = &gpu.device;
    let source = include_str!("../fog.wgsl").replace("rgba16float", "rgba32float");
    let shader = device.create_shader_module(ShaderModuleDescriptor {
        label: Some("dense_tau"),
        source: ShaderSource::Wgsl(source.into()),
    });
    let pipe = device.create_compute_pipeline(&ComputePipelineDescriptor {
        label: None,
        layout: None,
        module: &shader,
        entry_point: Some("dense_tau"),
        compilation_options: Default::default(),
        cache: None,
    });
    let rays = device.create_buffer_init(&util::BufferInitDescriptor {
        label: None,
        usage: BufferUsages::STORAGE,
        contents: &inputs(),
    });
    let report = device.create_buffer(&BufferDescriptor {
        label: None,
        size: (4 * W * H + 32 * 49 * N) as u64,
        mapped_at_creation: false,
        usage: BufferUsages::STORAGE | BufferUsages::COPY_SRC,
    });
    let group = device.create_bind_group(&BindGroupDescriptor {
        label: None,
        layout: &pipe.get_bind_group_layout(0),
        entries: &[
            BindGroupEntry {
                binding: 0,
                resource: rays.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 1,
                resource: report.as_entire_binding(),
            },
            BindGroupEntry {
                binding: 2,
                resource: BindingResource::TextureView(atlas),
            },
        ],
    });
    let mut pass = commands.begin_compute_pass(&Default::default());
    pass.set_pipeline(&pipe);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups((W / 16) as u32, (H / 8) as u32, 1);
    report
}

fn expected(q: [f32; 4]) -> [f64; 12] {
    let mut out = reference(q, sample);
    let [x, y, _, _] = q;
    for k in 0..4 {
        let (a, wx) = tap(x, k % 2, W);
        let (b, wy) = tap(y, k / 2, H);
        if fault(index(a, b)) != 0 {
            out[k] = 0.;
            if wx * wy > 0. {
                out[7] = 0.;
            }
        }
    }
    if out[7] == 1. && out[4..7].iter().any(|d| 1. - out[11] + d < 0.) {
        out[7] = -1.;
    }
    if out[7] != 1. {
        out[4..7].fill(0.);
        let analytic = 1. - 0.5 * out[11];
        out[8..11].fill(analytic);
    }
    out
}

fn edge(i: usize, z: usize) -> [f64; 4] {
    if z == 0 {
        return [0.; 4];
    }
    if fault(i) != 0 {
        return [0., 0., 0., -1.];
    }
    let rgb = reference([i as f32, 0., (z - 1) as f32, 1.], sample);
    [rgb[4], rgb[5], rgb[6], sample(i, 0, z - 1).0]
}

pub fn run() -> ExitCode {
    let gpu = match open(Features::empty(), &[(EDGE, USAGES)]) {
        Ok(gpu) => gpu,
        Err(skip) => return skip,
    };
    let mut queries = Vec::new();
    for z in 0..48 {
        for u in [0., 1. / 128., 0.5, 1.] {
            for x in 0..N {
                queries.push([x as f32, 0., z as f32, u]);
            }
            for (x, y) in [(0.25, 0.5), (9.5, 0.), (11.5, 0.5), (127.5, 71.5)] {
                queries.push([x, y, z as f32, u]);
            }
        }
    }
    let size = extent((W * 7) as u32, (H * 7) as u32, 1);
    let atlas = gpu.texture(size, EDGE, 1, USAGES);
    // Poison before the dispatch to catch unwritten black or padded edges.
    let bytes = W * H * 49 * 16;
    gpu.queue.write_texture(
        atlas.as_image_copy(),
        &vec![0xff; bytes],
        TexelCopyBufferLayout {
            bytes_per_row: Some(size.width * 16),
            ..Default::default()
        },
        size,
    );
    let view = atlas.create_view(&Default::default());
    let mut commands = gpu.device.create_command_encoder(&Default::default());
    let report = produce(&gpu, &mut commands, &view);
    let output = encode(&gpu, &mut commands, &queries, &view, None);
    // All three copies follow both passes. compare_rows submits once.
    let checks = [
        gpu.read_buffer(&mut commands, &report, vec![0; report.size() as usize]),
        gpu.readback(&mut commands, &atlas, 0, vec![0; bytes]),
        gpu.read_buffer(&mut commands, &output, vec![0; output.size() as usize]),
    ];
    let edges: Vec<_> = (0..N)
        .map(|i| std::array::from_fn::<_, 49, _>(|z| edge(i, z)))
        .collect();
    let mut peak = [0f64; 4];
    let mut statuses = [0usize; 3];
    let mut rejected = 0;
    let mut relative = 0f64;
    let mut traces = Vec::new();
    gpu.compare_rows(commands, &checks, |which, y, row, _| match which {
        0 => {
            traces.extend_from_slice(&row[W * H * 4..]);
            for (i, &word) in row[..W * H * 4].as_chunks::<4>().0.iter().enumerate() {
                let status = u32::from_le_bytes(word);
                assert_ne!(status >> 8, 0);
                assert_eq!(status & 255, fault(index(i % W, i / W)));
                rejected += usize::from(status & 255 != 0);
            }
        }
        1 => {
            for (x, texel) in row.as_chunks::<16>().0.iter().enumerate() {
                let z = (y / H) * 7 + x / W;
                let i = index(x % W, y % H);
                // Compare every physical texel to its first instance's raw
                // register value, including invalidation and the padded tail.
                let start = (i * 49 + z) * 32;
                assert_eq!(texel, &traces[start..start + 16]);
                let want = edges[i][z];
                for (k, &bits) in texel.as_chunks::<4>().0.iter().enumerate() {
                    let got = f32::from_le_bytes(bits) as f64;
                    let err = (got - want[k]).abs();
                    if k == 3 || want[k] == 0. {
                        assert_eq!(got, want[k], "({x},{y}) edge {z} channel {k}");
                    }
                    assert!(
                        err < 5e-6,
                        "({x},{y}) edge {z} channel {k}: {got} vs {}",
                        want[k]
                    );
                    peak[0] = peak[0].max(err);
                }
            }
        }
        2 => {
            for (&q, record) in queries.iter().zip(row.as_chunks::<48>().0) {
                let want = expected(q);
                statuses[(want[7] + 1.) as usize] += 1;
                for (k, &bits) in record.as_chunks::<4>().0.iter().enumerate() {
                    let got = f32::from_le_bytes(bits) as f64;
                    let err = (got - want[k]).abs();
                    assert!(err < 5e-6, "{q:?} channel {k}: {got} vs {}", want[k]);
                    if want[k] == 0. {
                        assert_eq!(got, 0.);
                    }
                    if (4..7).contains(&k) && want[k] != 0. {
                        relative = relative.max(err / want[k].abs());
                    }
                    peak[1 + k / 4] = peak[1 + k / 4].max(err);
                    if k == 4 && (q == [6., 0., 0., 1. / 128.] || q == [7., 0., 0., 1. / 128.]) {
                        println!("  xyzu={q:?} red={got:.10} f64={:.10}", want[k]);
                    }
                }
            }
        }
        _ => unreachable!(),
    });
    assert!(relative < 0.00005);
    assert!(statuses.iter().all(|n| *n > 0));
    let [negative, invalid, accepted] = statuses;
    println!(
        "PASS dense_tau -> alpha submissions=1 dispatches=2 atlas_bytes={bytes} edges={} rejected_columns={rejected}",
        W * H * 49
    );
    println!(
        "  queries={} result_bytes={} report_bytes={} accepted={accepted} invalid={invalid} negative={negative}",
        queries.len(),
        output.size(),
        report.size()
    );
    println!(
        "  peak_abs_edge_ratio_delta_resolved={peak:.10?} peak_relative_delta_pct={:.9}",
        100. * relative
    );
    ExitCode::SUCCESS
}

#[test]
fn receiver_faults_and_padding() {
    assert_eq!(inputs().len(), N * (16 + 48 * 64));
    for z in 1..=48 {
        assert_eq!(edge(8, z), [0., 0., 0., 0.125]);
        assert_eq!(edge(10, z), [0., 0., 0., -1.]);
        assert_eq!(edge(12, z), [0., 0., 0., -1.]);
        assert_eq!(edge(13, z), [0.; 4]);
    }
    let short = edge(9, 1);
    assert!(short[0] > 0.);
    assert_eq!(edge(9, 48), [short[0], short[1], short[2], 0.]);
    assert_eq!(expected([9., 0., 0., 0.5])[7], 1.); // failed neighbor has zero weight
    assert_eq!(expected([9.5, 0., 0., 0.])[7], 0.); // high edge at u=0
    assert_eq!(expected([11., 0., 0., 0.5])[7], -1.);
    assert_eq!(edge(6, 1)[..3], edge(7, 1)[..3]);
    assert!(expected([6., 0., 0., 1. / 128.])[4] < expected([7., 0., 0., 1. / 128.])[4]);
}
